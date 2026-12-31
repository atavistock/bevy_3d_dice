//! Two-entry trajectory queues and nonblocking background refill.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};

use bevy::{
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use itertools::Itertools;

use crate::dice::{DiceRoll, DieKind, RollOutcome};
use crate::sim::{RecordedThrow, SimulationInput, simulate_throw};

use super::{
    arena::DiceArena,
    cache_assets::{
        CacheKey, GeometryCache, PreparedGeometry, SimulationTemplate, corrections, current_stamp, prepare_geometry,
        snapshot,
    },
    cached_roll::{
        PrecomputeRequest, RollFailed, RollFailure, RollRequest, base_composition, validate_outcome, validate_roll,
    },
    diceset::Diceset,
    playback::Playback,
    plugin::ArenaDefaults,
    rng::{DiceRng, DiceSimulationRng},
    roller::RollComplete,
};

/// Number of ready recordings retained for each arena and physical dice composition.
pub const PRECOMPUTE_QUEUE_DEPTH: usize = 2;

#[derive(Default)]
struct CacheEntry {
    last_refill: u64,
    retry_failures: u32,
    retry_at: Duration,
    template: Option<Arc<SimulationTemplate>>,
    geometry: Option<Arc<PreparedGeometry>>,
    ready: VecDeque<RecordedThrow>,
    failure: Option<RollFailure>,
}

impl CacheEntry {
    fn uses(&self, template: &Arc<SimulationTemplate>) -> bool {
        self.template.as_ref().is_some_and(|current| Arc::ptr_eq(current, template))
    }

    fn needs_refill(&self, now: Duration) -> bool {
        now >= self.retry_at
            && self.template.is_some()
            && self.failure.is_none()
            && self.ready.len() < PRECOMPUTE_QUEUE_DEPTH
    }
}

struct PendingPresentation {
    roll_id: u64,
    arena: Entity,
    roll: DiceRoll,
    outcome: RollOutcome,
    key: CacheKey,
    values: Vec<u32>,
}

struct JobOutput {
    recording: RecordedThrow,
    geometry: Arc<PreparedGeometry>,
}

struct CacheJob {
    key: CacheKey,
    template: Arc<SimulationTemplate>,
    task: Task<Result<JobOutput, RollFailure>>,
}

/// A roll being played, and the template its recording was made from.
struct ActiveRoll {
    request: PendingPresentation,
    template: Arc<SimulationTemplate>,
    playback: Playback,
}

/// Holds two ready throws per observed composition and one background refill job per queue.
#[derive(Resource, Default)]
pub struct PrecomputeCache {
    entries: HashMap<CacheKey, CacheEntry>,
    shared_geometry: GeometryCache,
    pending: VecDeque<PendingPresentation>,
    active: HashMap<Entity, ActiveRoll>,
    resting: HashMap<Entity, Vec<Entity>>,
    jobs: Vec<CacheJob>,
    refill_serial: u64,
    modified_meshes: HashSet<AssetId<Mesh>>,
}

impl PrecomputeCache {
    /// Ready recordings for the expression's base dice after keep modifiers.
    pub fn ready_count(&self, arena: Entity, roll: &DiceRoll) -> usize {
        let Ok(kinds) = base_composition(roll) else { return 0 };
        self.entries.get(&CacheKey { arena, kinds }).map_or(0, |entry| entry.ready.len())
    }

    /// Number of arena/composition queues currently observed.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    fn request(&mut self, request: RollRequest, rng: &mut DiceRng) -> Result<(), RollFailure> {
        validate_roll(&request.roll)?;
        let outcome = request.outcome.unwrap_or_else(|| request.roll.roll_detailed(rng));
        validate_outcome(&request.roll, &outcome)?;
        let PhysicalDice { kinds, values } = physical_dice(&outcome);
        let key = CacheKey { arena: request.arena, kinds };
        self.observe(key.clone());
        self.pending.push_back(PendingPresentation {
            roll_id: request.roll_id,
            arena: request.arena,
            roll: request.roll,
            outcome,
            key,
            values,
        });
        Ok(())
    }

    /// Keeps a queue for `key`, giving it another chance if it had failed.
    fn observe(&mut self, key: CacheKey) {
        self.entries.entry(key).or_default().failure = None;
    }

    fn refresh(&mut self, world: &World) {
        self.shared_geometry.invalidate(&self.modified_meshes);
        self.entries.retain(|key, _| world.get::<DiceArena>(key.arena).is_some());
        self.resting.retain(|arena, _| world.get::<DiceArena>(*arena).is_some());
        for (key, entry) in self.entries.iter_mut() {
            let stamp = current_stamp(world, key);
            if let (Ok(Some(stamp)), Some(template)) = (&stamp, &entry.template)
                && template.stamp == *stamp
                && !stamp.uses_any(&self.modified_meshes)
            {
                continue;
            }
            *entry = CacheEntry { last_refill: entry.last_refill, ..default() };
            let template = stamp.and_then(|stamp| {
                stamp.map(|stamp| snapshot(world, key, stamp, &mut self.shared_geometry)).transpose()
            });
            match template {
                Ok(template) => entry.template = template.map(Arc::new),
                Err(err) => entry.failure = Some(err),
            }
        }
        self.modified_meshes.clear();
    }

    fn collect_jobs(&mut self, now: Duration) {
        let finished: Vec<_> = self
            .jobs
            .extract_if(.., |job| job.task.is_finished())
            .filter_map(|mut job| check_ready(&mut job.task).map(|result| (job, result)))
            .collect();
        for (job, result) in finished {
            self.finish_job(job, result, now);
        }
    }

    /// Stores a finished job's result unless its queue changed while it ran.
    fn finish_job(&mut self, job: CacheJob, result: Result<JobOutput, RollFailure>, now: Duration) {
        let Some(entry) = self.entries.get_mut(&job.key) else { return };
        if !entry.uses(&job.template) {
            return;
        }
        match result {
            Ok(output) => {
                entry.retry_failures = 0;
                entry.retry_at = Duration::ZERO;
                entry.geometry = Some(output.geometry);
                if entry.ready.len() < PRECOMPUTE_QUEUE_DEPTH {
                    entry.ready.push_back(output.recording);
                }
            }
            Err(err) => {
                warn!("could not precompute dice for {:?}: {err}", job.key.arena);
                if err == RollFailure::SimulationFailed {
                    let delay = Duration::from_millis(250 << entry.retry_failures.min(5));
                    entry.retry_failures += 1;
                    entry.retry_at = now.saturating_add(delay);
                } else {
                    entry.failure = Some(err);
                }
            }
        }
    }

    fn next_refill_key(&self, now: Duration) -> Option<CacheKey> {
        self.entries
            .iter()
            .filter(|(key, entry)| entry.needs_refill(now) && !self.jobs.iter().any(|job| &job.key == *key))
            .min_by_key(|(key, entry)| {
                let pending_index = self.pending.iter().position(|request| &request.key == *key);
                let urgent = entry.ready.is_empty() && pending_index.is_some();
                (!urgent, entry.last_refill, pending_index.unwrap_or(usize::MAX), entry.ready.len())
            })
            .map(|(key, _)| key.clone())
    }

    /// Starts one job per queue, most urgent first, up to the pool's thread count.
    fn refill(&mut self, world: &mut World) {
        let now = world.resource::<Time<Real>>().elapsed();
        while self.jobs.len() < AsyncComputeTaskPool::get().thread_num() {
            let Some(key) = self.next_refill_key(now) else { return };
            self.spawn_job(world, key);
        }
    }

    fn spawn_job(&mut self, world: &mut World, key: CacheKey) {
        let Some(entry) = self.entries.get_mut(&key) else { return };
        let Some(template) = entry.template.clone() else { return };
        let geometry = entry.geometry.clone();
        self.refill_serial = self.refill_serial.wrapping_add(1);
        entry.last_refill = self.refill_serial;
        let seed = world.resource_mut::<DiceSimulationRng>().next_seed();
        let input = template.clone();
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let geometry = match geometry {
                Some(geometry) => geometry,
                None => Arc::new(prepare_geometry(&input)?),
            };
            let recording = simulate_throw(SimulationInput {
                arena: (&input.arena).into(),
                kinds: input.kinds.clone(),
                colliders: geometry.colliders.clone(),
                orientations: input.orientations.clone(),
                gravity: input.gravity,
                seed,
            })?;
            Ok(JobOutput { recording, geometry })
        });
        self.jobs.push(CacheJob { key, template, task });
    }

    fn play(&mut self, world: &mut World) {
        let delta = world.resource::<Time>().delta_secs();
        for (arena, mut roll) in std::mem::take(&mut self.active) {
            let unchanged = self.entries.get(&roll.request.key).is_some_and(|entry| entry.uses(&roll.template));
            let failure = if world.get::<DiceArena>(arena).is_none() {
                RollFailure::MissingArena
            } else if !unchanged {
                RollFailure::ArenaChanged
            } else if !roll.playback.is_intact(world) {
                RollFailure::DiceRemoved
            } else {
                if roll.playback.advance(world, delta) {
                    self.resting.insert(arena, roll.playback.into_dice());
                    complete(world, roll.request);
                } else {
                    self.active.insert(arena, roll);
                }
                continue;
            };
            roll.playback.abort(world);
            fail(world, &roll.request, failure);
        }
    }

    fn start_ready(&mut self, world: &mut World) {
        let mut blocked: HashSet<Entity> = self.active.keys().copied().collect();
        for request in std::mem::take(&mut self.pending) {
            if blocked.contains(&request.arena) {
                self.pending.push_back(request);
                continue;
            }
            match self.start_playback(world, &request) {
                Ok(Some((template, playback))) => {
                    blocked.insert(request.arena);
                    self.active.insert(request.arena, ActiveRoll { request, template, playback });
                }
                Ok(None) => {
                    blocked.insert(request.arena);
                    self.pending.push_back(request);
                }
                Err(reason) => fail(world, &request, reason),
            }
        }
    }

    /// Plays the next recording for `request`; `None` while the queue is cold.
    fn start_playback(
        &mut self,
        world: &mut World,
        request: &PendingPresentation,
    ) -> Result<Option<(Arc<SimulationTemplate>, Playback)>, RollFailure> {
        let arena = world.get::<DiceArena>(request.arena).ok_or(RollFailure::MissingArena)?;
        let layer = arena.render_layer.unwrap_or(world.resource::<ArenaDefaults>().render_layer);
        let entry = self.entries.get_mut(&request.key).ok_or(RollFailure::MissingArena)?;
        if let Some(reason) = entry.failure.clone()
            && entry.ready.is_empty()
        {
            return Err(reason);
        }
        let (Some(template), Some(geometry), Some(recording)) =
            (entry.template.clone(), &entry.geometry, entry.ready.front())
        else {
            return Ok(None);
        };
        // The recording stays queued until nothing can fail any more.
        let corrections = corrections(&template, geometry, recording, &request.values)?;
        let diceset = world.get::<Diceset>(template.arena.diceset).ok_or(RollFailure::MissingDiceset)?;
        let handles = diceset.handles().cloned().ok_or(RollFailure::AssetUnavailable)?;
        let Some(recording) = entry.ready.pop_front() else { return Ok(None) };
        let leaving = self.resting.remove(&request.arena).unwrap_or_default();
        let playback = Playback::start(world, request.arena, recording, corrections, &handles, layer, leaving);
        Ok(Some((template, playback)))
    }
}

/// Dice as thrown, sorted by mesh index; a d100 splits into tens and ones dice.
struct PhysicalDice {
    kinds: Vec<DieKind>,
    values: Vec<u32>,
}

fn physical_dice(outcome: &RollOutcome) -> PhysicalDice {
    let dice = outcome.dice.iter().flat_map(|die| {
        let ones = (DieKind::D10, die.value % 10);
        match die.kind {
            DieKind::D100 => [Some((DieKind::D100, die.value % 100 / 10 * 10)), Some(ones)],
            DieKind::D10 => [Some(ones), None],
            kind => [Some((kind, die.value)), None],
        }
    });
    let (kinds, values) = dice.flatten().sorted_by_key(|(kind, _)| kind.mesh_index()).unzip();
    PhysicalDice { kinds, values }
}

fn fail(world: &mut World, request: &PendingPresentation, reason: RollFailure) {
    world.write_message(RollFailed { roll_id: request.roll_id, arena: request.arena, reason });
}

fn complete(world: &mut World, request: PendingPresentation) {
    world.write_message(RollComplete {
        roll_id: request.roll_id,
        arena: request.arena,
        roll: request.roll,
        outcome: request.outcome,
    });
}

pub fn queue_cached_rolls(
    mut requests: MessageReader<RollRequest>,
    mut warming: MessageReader<PrecomputeRequest>,
    mut mesh_events: MessageReader<AssetEvent<Mesh>>,
    mut cache: ResMut<PrecomputeCache>,
    mut rng: ResMut<DiceRng>,
    mut failed: MessageWriter<RollFailed>,
) {
    for event in mesh_events.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Removed { id } = event {
            cache.modified_meshes.insert(*id);
        }
    }
    for request in requests.read() {
        if let Err(reason) = cache.request(request.clone(), &mut rng) {
            failed.write(RollFailed { roll_id: request.roll_id, arena: request.arena, reason });
        }
    }
    for request in warming.read() {
        match base_composition(&request.roll) {
            Ok(kinds) => cache.observe(CacheKey { arena: request.arena, kinds }),
            Err(err) => warn!("cannot precompute expression: {err}"),
        }
    }
}

pub fn update_precompute_cache(world: &mut World) {
    world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| {
        cache.refresh(world);
        cache.collect_jobs(world.resource::<Time<Real>>().elapsed());
        cache.play(world);
        cache.start_ready(world);
        cache.refill(world);
    });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::dice::RolledDie;
    use crate::render::diceset::GltfAssetHandles;
    use crate::render::{DiceImpact, SpawnedDie};
    use crate::sim::{ImpactSurface, RecordedImpact, load_orientations_from_bytes};

    fn fixture() -> (App, Entity, DiceRoll) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<PrecomputeCache>();
        app.insert_resource(DiceRng::from_seed(1234));
        app.insert_resource(DiceSimulationRng::from_seed(4321));
        app.insert_resource(ArenaDefaults { render_layer: 0, studio: false });
        app.add_message::<RollComplete>();
        app.add_message::<RollFailed>();
        app.add_message::<DiceImpact>();
        app.finish();
        app.cleanup();
        let world = app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(1.0, 1.0, 1.0));
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let orientations = load_orientations_from_bytes(
            br#"{"extras":{"dice_orientations":{"d6":{
            "1":[0,1,0],"2":[1,0,0],"3":[0,0,1],"4":[0,0,-1],"5":[-1,0,0],"6":[0,-1,0]
        }}}}"#,
        );
        let mut diceset = Diceset::custom_with("cube", orientations);
        diceset.handles = Some(GltfAssetHandles::for_test(mesh, material));
        let diceset = world.spawn(diceset).id();
        let arena = world.spawn(DiceArena::default().diceset(diceset)).id();
        (app, arena, DiceRoll::parse("1d6").expect("valid expression"))
    }

    fn submit(world: &mut World, arena: Entity, roll: &DiceRoll, roll_id: u64) {
        let request = RollRequest {
            arena,
            roll_id,
            roll: roll.clone(),
            outcome: Some(RollOutcome {
                total: 6,
                term_lengths: vec![1],
                dice: vec![RolledDie { kind: DieKind::D6, value: 6, negate: false }],
            }),
        };
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| {
            cache.request(request, &mut world.resource_mut::<DiceRng>()).expect("valid request");
            cache.refresh(world);
        });
    }

    fn recording() -> RecordedThrow {
        RecordedThrow {
            kinds: vec![DieKind::D6],
            impacts: Box::new([RecordedImpact { time: 0.005, body: 0, strength: 0.5, surface: ImpactSurface::Table }]),
            positions: [Vec3::Y * 0.5; 2].into(),
            rotations: [Quat::IDENTITY; 2].into(),
        }
    }

    fn fill(world: &mut World, arena: Entity, count: usize) {
        let mut cache = world.resource_mut::<PrecomputeCache>();
        let entry = cache.entries.get_mut(&CacheKey { arena, kinds: vec![DieKind::D6] }).expect("registered queue");
        entry.geometry =
            Some(Arc::new(prepare_geometry(entry.template.as_ref().expect("ready assets")).expect("cube geometry")));
        for _ in 0..count {
            entry.ready.push_back(recording());
        }
    }

    fn present(world: &mut World) {
        world.resource_mut::<Time>().advance_by(Duration::from_secs(1));
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| {
            cache.play(world);
            cache.start_ready(world);
        });
    }

    #[test]
    fn geometry_is_shared_across_compositions_and_arenas_and_replaced_on_mesh_change() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        let other_arena = world.spawn(world.get::<DiceArena>(arena).expect("arena").clone()).id();
        let first_key = CacheKey { arena, kinds: vec![DieKind::D6] };
        let other_key = CacheKey { arena: other_arena, kinds: vec![DieKind::D6; 4] };
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| {
            cache.entries.entry(other_key.clone()).or_default();
            cache.refresh(world);
            let first = cache.entries[&first_key].template.clone().expect("first template");
            let other = cache.entries[&other_key].template.clone().expect("other template");
            for geometry in other.geometry.iter() {
                assert!(Arc::ptr_eq(&first.geometry[0], geometry));
            }
            let prepared_first = prepare_geometry(&first).expect("first geometry");
            let prepared_other = prepare_geometry(&other).expect("other geometry");
            for symmetry in prepared_other.symmetries.iter() {
                assert!(Arc::ptr_eq(&prepared_first.symmetries[0], symmetry));
            }
            let diceset = world.get::<Diceset>(first.arena.diceset).expect("diceset");
            let mesh = diceset.handles().expect("handles").mesh(DieKind::D6.mesh_index());
            world
                .resource_mut::<Assets<Mesh>>()
                .insert(mesh.id(), Cuboid::new(2.0, 2.0, 2.0).mesh().build())
                .expect("mesh exists");
            cache.modified_meshes.insert(mesh.id());
            cache.refresh(world);
            let replacement = cache.entries[&first_key].template.as_ref().expect("replacement");
            let other_replacement = cache.entries[&other_key].template.as_ref().expect("other replacement");
            assert!(!Arc::ptr_eq(&first.geometry[0], &replacement.geometry[0]));
            assert!(Arc::ptr_eq(&replacement.geometry[0], &other_replacement.geometry[0]));
            let prepared_replacement = prepare_geometry(replacement).expect("replacement geometry");
            assert!(!Arc::ptr_eq(&prepared_first.symmetries[0], &prepared_replacement.symmetries[0]));
        });
    }

    #[test]
    fn cold_cache_waits_without_failure_then_plays_filled_entry() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        world.resource_mut::<Time<Real>>().advance_by(Duration::from_secs(120));
        for _ in 0..3 {
            present(world);
        }
        assert_eq!(world.resource::<PrecomputeCache>().pending.len(), 1);
        assert!(world.resource::<PrecomputeCache>().active.is_empty());
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
        assert!(world.resource::<Messages<RollComplete>>().is_empty());
        fill(world, arena, 1);
        present(world);
        assert_eq!(world.resource::<PrecomputeCache>().ready_count(arena, &roll), 0);
        assert_eq!(world.resource::<PrecomputeCache>().active.len(), 1);
        present(world);
        present(world);
        let completed: Vec<_> = world.resource_mut::<Messages<RollComplete>>().drain().collect();
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].roll_id, 1);
        assert_eq!(completed[0].outcome.total, 6);
        let impacts: Vec<_> = world.resource_mut::<Messages<DiceImpact>>().drain().collect();
        assert_eq!(impacts.len(), 1, "each recorded hit is announced once");
        assert_eq!(impacts[0].arena, arena);
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
        let diceset = world.get::<DiceArena>(arena).expect("arena").diceset;
        let orientations = world.get::<Diceset>(diceset).expect("diceset").orientations.clone();
        let mut dice = world.query::<(&SpawnedDie, &Transform, Option<&avian3d::prelude::RigidBody>)>();
        let (_, transform, body) = dice.iter(world).next().expect("rendered die");
        assert_eq!(orientations.up_face(DieKind::D6, transform.rotation), Some("6"));
        assert!(body.is_none());
    }

    #[test]
    fn exhausted_queue_preserves_fifo_until_next_fill() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        for roll_id in 1..=3 {
            submit(world, arena, &roll, roll_id);
        }
        fill(world, arena, PRECOMPUTE_QUEUE_DEPTH);
        for _ in 0..4 {
            present(world);
        }
        assert_eq!(world.resource::<PrecomputeCache>().pending.len(), 1);
        assert!(world.resource::<PrecomputeCache>().active.is_empty());
        assert_eq!(world.resource::<PrecomputeCache>().ready_count(arena, &roll), 0);
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
        world.resource_mut::<Time<Real>>().advance_by(Duration::from_secs(120));
        present(world);
        assert_eq!(world.resource::<Messages<RollComplete>>().len(), 2);
        fill(world, arena, 1);
        present(world);
        present(world);
        let completed: Vec<_> =
            world.resource_mut::<Messages<RollComplete>>().drain().map(|event| event.roll_id).collect();
        assert_eq!(completed, vec![1, 2, 3]);
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
    }

    #[test]
    fn cold_cache_waits_for_asset_loading_without_a_timeout() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        let diceset = world.get::<DiceArena>(arena).expect("arena").diceset;
        let handles = world.get_mut::<Diceset>(diceset).expect("diceset").handles.take();
        submit(world, arena, &roll, 1);
        world.resource_mut::<Time<Real>>().advance_by(Duration::from_secs(120));
        present(world);
        assert_eq!(world.resource::<PrecomputeCache>().pending.len(), 1);
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
        world.get_mut::<Diceset>(diceset).expect("diceset").handles = handles;
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| cache.refresh(world));
        fill(world, arena, 1);
        present(world);
        present(world);
        assert_eq!(world.resource::<Messages<RollComplete>>().len(), 1);
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
    }

    #[test]
    fn background_refill_serves_cold_request_and_restores_two_entries() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            world.resource_mut::<Time>().advance_by(Duration::from_millis(100));
            world.resource_mut::<Time<Real>>().advance_by(Duration::from_millis(100));
            update_precompute_cache(world);
            assert!(world.resource::<Messages<RollFailed>>().is_empty());
            let cache = world.resource::<PrecomputeCache>();
            assert!(cache.ready_count(arena, &roll) <= PRECOMPUTE_QUEUE_DEPTH);
            if cache.ready_count(arena, &roll) == PRECOMPUTE_QUEUE_DEPTH
                && cache.active.is_empty()
                && cache.pending.is_empty()
            {
                assert!(cache.jobs.is_empty());
                break;
            }
            assert!(Instant::now() < deadline, "background queue did not fill");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(world.resource::<Messages<RollComplete>>().len(), 1);
        submit(world, arena, &roll, 2);
        update_precompute_cache(world);
        let cache = world.resource::<PrecomputeCache>();
        assert_eq!(cache.ready_count(arena, &roll), 1);
        assert!(!cache.jobs.is_empty(), "consuming a recording schedules replacement immediately");
    }

    #[test]
    fn arena_changes_discard_precomputed_trajectories() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        fill(world, arena, 2);
        world.get_mut::<DiceArena>(arena).expect("arena").size.x += 1.0;
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| cache.refresh(world));
        assert_eq!(world.resource::<PrecomputeCache>().ready_count(arena, &roll), 0);
        present(world);
        assert_eq!(world.resource::<PrecomputeCache>().pending.len(), 1);
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
    }

    #[test]
    fn failed_simulation_keeps_waiters_and_schedules_another_attempt() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        let key = CacheKey { arena, kinds: vec![DieKind::D6] };
        let mut cache = world.resource_mut::<PrecomputeCache>();
        let template = cache.entries[&key].template.clone().expect("ready template");
        cache.jobs.push(CacheJob {
            key,
            template,
            task: AsyncComputeTaskPool::get().spawn(async { Err(RollFailure::SimulationFailed) }),
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cache.jobs.is_empty() {
            cache.collect_jobs(Duration::ZERO);
            assert!(Instant::now() < deadline, "completed task was not collected");
            std::thread::yield_now();
        }
        update_precompute_cache(world);
        assert!(world.resource::<PrecomputeCache>().jobs.is_empty());
        world.resource_mut::<Time<Real>>().advance_by(Duration::from_millis(249));
        update_precompute_cache(world);
        assert!(world.resource::<PrecomputeCache>().jobs.is_empty());
        world.resource_mut::<Time<Real>>().advance_by(Duration::from_millis(1));
        update_precompute_cache(world);
        let cache = world.resource::<PrecomputeCache>();
        assert_eq!(cache.pending.len(), 1);
        assert!(!cache.jobs.is_empty());
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
    }

    #[test]
    fn stale_background_result_cannot_repopulate_changed_arena() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        let key = CacheKey { arena, kinds: vec![DieKind::D6] };
        {
            let mut cache = world.resource_mut::<PrecomputeCache>();
            let template = cache.entries[&key].template.clone().expect("ready template");
            let geometry = Arc::new(prepare_geometry(&template).expect("cube geometry"));
            cache.jobs.push(CacheJob {
                key,
                template,
                task: AsyncComputeTaskPool::get().spawn(async { Ok(JobOutput { recording: recording(), geometry }) }),
            });
        }
        world.get_mut::<DiceArena>(arena).expect("arena").center.x += 10.0;
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| cache.refresh(world));
        let mut cache = world.resource_mut::<PrecomputeCache>();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cache.jobs.is_empty() {
            cache.collect_jobs(Duration::ZERO);
            assert!(Instant::now() < deadline, "completed task was not collected");
            std::thread::yield_now();
        }
        assert_eq!(cache.ready_count(arena, &roll), 0);
        assert_eq!(cache.pending.len(), 1);
    }

    fn finish_job(cache: &mut PrecomputeCache, key: &CacheKey, now: Duration, success: bool) {
        let template = cache.entries[key].template.clone().expect("template");
        let geometry = Arc::new(prepare_geometry(&template).expect("geometry"));
        cache.jobs.push(CacheJob {
            key: key.clone(),
            template,
            task: AsyncComputeTaskPool::get().spawn(async move {
                if success {
                    Ok(JobOutput { recording: recording(), geometry })
                } else {
                    Err(RollFailure::SimulationFailed)
                }
            }),
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cache.jobs.is_empty() {
            cache.collect_jobs(now);
            assert!(Instant::now() < deadline, "completed task was not collected");
            std::thread::yield_now();
        }
    }

    #[test]
    fn retries_back_off_to_cap_and_reset_after_success_or_input_change() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        let key = CacheKey { arena, kinds: vec![DieKind::D6] };
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| {
            let now = Duration::from_secs(20);
            for delay in [250, 500, 1000, 2000, 4000, 8000, 8000] {
                finish_job(&mut cache, &key, now, false);
                assert_eq!(cache.entries[&key].retry_at, now + Duration::from_millis(delay));
                assert!(cache.entries[&key].failure.is_none());
                assert_eq!(cache.pending.len(), 1);
            }
            finish_job(&mut cache, &key, now, true);
            assert_eq!(cache.entries[&key].retry_at, Duration::ZERO);
            assert_eq!(cache.entries[&key].retry_failures, 0);
            finish_job(&mut cache, &key, now, false);
            assert_eq!(cache.entries[&key].retry_at, now + Duration::from_millis(250));
            world.get_mut::<DiceArena>(arena).expect("arena").size.x += 1.0;
            cache.refresh(world);
            assert_eq!(cache.entries[&key].retry_at, Duration::ZERO);
            assert_eq!(cache.entries[&key].retry_failures, 0);
        });
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
    }

    #[test]
    fn waiting_empty_queue_precedes_topups_and_backoff_allows_other_work() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        let other_arena = world.spawn(world.get::<DiceArena>(arena).expect("arena").clone()).id();
        submit(world, arena, &roll, 1);
        submit(world, other_arena, &roll, 2);
        let urgent = CacheKey { arena, kinds: vec![DieKind::D6] };
        let topup = CacheKey { arena: other_arena, kinds: vec![DieKind::D6] };
        fill(world, other_arena, 1);
        world.resource_scope(|_, mut cache: Mut<PrecomputeCache>| {
            cache.entries.get_mut(&urgent).expect("urgent").last_refill = 2;
            cache.entries.get_mut(&topup).expect("topup").last_refill = 1;
            cache.pending.retain(|request| request.arena == arena);
            assert_eq!(cache.next_refill_key(Duration::ZERO), Some(urgent.clone()));
            // Complete a failed attempt before testing eligibility during backoff.
            finish_job(&mut cache, &urgent, Duration::ZERO, false);
            assert_eq!(cache.next_refill_key(Duration::ZERO), Some(topup));
            assert_eq!(cache.pending.len(), 1);
        });
    }

    #[test]
    fn warming_uses_base_composition_and_preserves_gameplay_rng() {
        use rand::Rng;
        let (mut app, arena, _) = fixture();
        let world = app.world_mut();
        world.init_resource::<Messages<RollRequest>>();
        world.init_resource::<Messages<PrecomputeRequest>>();
        world.init_resource::<Messages<AssetEvent<Mesh>>>();
        let roll = DiceRoll::parse("1d6").expect("roll").with_explode();
        let mut schedule = Schedule::default();
        schedule.add_systems(queue_cached_rolls);
        for _ in 0..3 {
            world.write_message(PrecomputeRequest { arena, roll: roll.clone() });
            schedule.run(world);
        }
        world.resource_scope(|world, mut cache: Mut<PrecomputeCache>| cache.refresh(world));
        fill(world, arena, 2);
        assert_eq!(world.resource::<PrecomputeCache>().entry_count(), 1);
        assert_eq!(world.resource::<PrecomputeCache>().ready_count(arena, &roll), 2);
        for _ in 0..20 {
            world.resource_mut::<DiceSimulationRng>().next_seed();
        }
        let mut expected = DiceRng::from_seed(1234);
        assert_eq!(world.resource_mut::<DiceRng>().next_u64(), expected.next_u64());
        world.write_message(RollRequest {
            arena,
            roll_id: 7,
            roll: roll.clone(),
            outcome: Some(RollOutcome {
                total: 8,
                term_lengths: vec![2],
                dice: vec![
                    RolledDie { kind: DieKind::D6, value: 6, negate: false },
                    RolledDie { kind: DieKind::D6, value: 2, negate: false },
                ],
            }),
        });
        schedule.run(world);
        let cache = world.resource::<PrecomputeCache>();
        assert!(cache.entries.contains_key(&CacheKey { arena, kinds: vec![DieKind::D6; 2] }));
        assert_eq!(cache.ready_count(arena, &roll), 2);
        assert_eq!(cache.pending.len(), 1);
        assert!(world.resource::<Messages<RollFailed>>().is_empty());
    }

    #[test]
    fn root_composition_shares_adjustments_but_separates_arenas() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        fill(world, arena, 2);
        let cache = world.resource::<PrecomputeCache>();
        assert_eq!(cache.ready_count(arena, &DiceRoll::parse("d6+10").expect("expression")), 2);
        assert_eq!(cache.ready_count(arena, &DiceRoll::parse("2d6").expect("expression")), 0);
        assert_eq!(cache.ready_count(Entity::PLACEHOLDER, &roll), 0);
    }

    #[test]
    fn separate_queues_refill_concurrently() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        let other_arena = world.spawn(world.get::<DiceArena>(arena).expect("arena").clone()).id();
        submit(world, arena, &roll, 1);
        submit(world, other_arena, &roll, 2);
        update_precompute_cache(world);
        let cache = world.resource::<PrecomputeCache>();
        let expected = AsyncComputeTaskPool::get().thread_num().min(2);
        assert_eq!(cache.jobs.len(), expected);
        assert!(expected < 2 || cache.jobs[0].key != cache.jobs[1].key);
    }

    #[test]
    fn failed_start_keeps_the_ready_recording() {
        let (mut app, arena, roll) = fixture();
        let world = app.world_mut();
        submit(world, arena, &roll, 1);
        fill(world, arena, 1);
        let diceset = world.get::<DiceArena>(arena).expect("arena").diceset;
        world.get_mut::<Diceset>(diceset).expect("diceset").handles = None;
        present(world);
        let failed: Vec<_> = world.resource_mut::<Messages<RollFailed>>().drain().collect();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].reason, RollFailure::AssetUnavailable);
        assert_eq!(world.resource::<PrecomputeCache>().ready_count(arena, &roll), 1);
    }

    #[test]
    fn percentile_faces_preserve_zero_and_hundred_conventions() {
        for value in [1, 10, 99, 100] {
            let outcome = RollOutcome {
                total: value as i32,
                term_lengths: vec![1],
                dice: vec![RolledDie { kind: DieKind::D100, value, negate: false }],
            };
            let PhysicalDice { kinds, values } = physical_dice(&outcome);
            assert_eq!(kinds, vec![DieKind::D10, DieKind::D100]);
            let combined = values.iter().sum::<u32>();
            assert_eq!(if combined == 0 { 100 } else { combined }, value);
        }
    }
}
