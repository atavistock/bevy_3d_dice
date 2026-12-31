//! Headless physics simulation that turns a throw into a recording.

use std::{cell::RefCell, time::Duration};

use avian3d::prelude::*;
use bevy::{
    ecs::{
        query::QueryData,
        schedule::{Schedules, SingleThreadedExecutor},
    },
    prelude::*,
    time::TimeUpdateStrategy,
};
use rand::{SeedableRng, rngs::StdRng};
use thiserror::Error;

use super::{
    DiceOrientations, ImpactSurface, MAX_DICE_PER_ROLL, RecordedImpact, RecordedThrow, SimulationArena,
    launch::{Launch, launches, random_unit},
    recording::{STEP_SECONDS, STEPS_PER_SECOND},
};
use crate::dice::DieKind;

/// Gravity, in die radii per second squared, at which the settling constants below apply as written.
const REFERENCE_GRAVITY: f32 = 60.0;

const MAX_STEPS: usize = 12 * STEPS_PER_SECOND;
const BRISK_STEPS: usize = 7 * STEPS_PER_SECOND / 2;
/// Attempts that must settle within `BRISK_STEPS`; the last ones may take `MAX_STEPS`.
const BRISK_ATTEMPTS: u64 = 4;
const MAX_ATTEMPTS: u64 = 6;

/// Least upward component of the top face for a die to count as lying flat.
const FLAT: f32 = 0.9985;
/// The same for dice still wedged after `WEDGED_AFTER` seconds; leveling hides the rest.
const NEARLY_FLAT: f32 = 0.985;
const WEDGED_AFTER: f32 = 1.8;
/// Speeds below which a die may be at rest.
const STILL_VELOCITY: f32 = 0.12;
const STILL_SPIN: f32 = 0.2;
const REST_STEPS: usize = 8;
/// Steps before a die that stopped off-face is tipped off whatever props it up.
const PROPPED_STEPS: usize = 10;
/// Steps over which a die eases onto its exact resting pose.
const FINISH_STEPS: usize = 18;

/// Sudden speed changes, in radii per second, of the softest and the hardest audible hits.
const SOFTEST_IMPACT: f32 = 3.0;
const HARDEST_IMPACT: f32 = 16.0;
/// Steps within which speed changes of one die belong to the same hit.
const IMPACT_STEPS: usize = 5;

/// Seconds into a throw after which rolling dice start to brake.
const BRAKE_START: f32 = 0.9;
/// Damping added per second of braking.
const LINEAR_BRAKE: f32 = 3.0;
const ANGULAR_BRAKE: f32 = 5.0;
/// Share of the table's damping that applies in the air.
const AIR_DAMPING: f32 = 0.2;

/// Angular damping of a die that pivots on a flat face, which contact points alone barely slow.
const PIVOT_DAMPING: f32 = 16.0;

/// Friction multiplier of a die; the floor carries the inverse, so only other contacts are slicker.
const DIE_GRIP: f32 = 0.55;
const WALL_FRICTION: f32 = 1.0;
const WALL_RESTITUTION: f32 = 0.45;

/// Everything one throw depends on; `colliders` pairs with `kinds`.
pub struct SimulationInput {
    pub arena: SimulationArena,
    pub kinds: Vec<DieKind>,
    pub colliders: Vec<Collider>,
    pub orientations: DiceOrientations,
    pub gravity: Vec3,
    pub seed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SimulationError {
    #[error("invalid dice simulation input")]
    InvalidInput,
    #[error("dice did not settle inside the arena within the simulation budget")]
    DidNotSettle,
}

/// Everything a headless app is built from; dice tuning is applied per die instead.
#[derive(Clone, Copy, PartialEq)]
struct AppKey {
    center: Vec3,
    size: Vec3,
    gravity: Vec3,
}

thread_local! {
    // Each thread keeps the app of its last settled throw for the next one.
    static CACHED_APP: RefCell<Option<(AppKey, App)>> = const { RefCell::new(None) };
}

/// Simulates a throw until every die lies flat, trying again with other seeds if one gets stuck.
pub fn simulate_throw(input: SimulationInput) -> Result<RecordedThrow, SimulationError> {
    let radius = validate_input(&input).ok_or(SimulationError::InvalidInput)?;
    let key = AppKey { center: input.arena.center, size: input.arena.size, gravity: input.gravity };
    let mut app = match CACHED_APP.take() {
        Some((cached_key, app)) if cached_key == key => app,
        _ => simulation_app(key),
    };
    let recording = (0..MAX_ATTEMPTS)
        .find_map(|attempt| {
            let steps = if attempt < BRISK_ATTEMPTS { BRISK_STEPS } else { MAX_STEPS };
            Throw::new(app.world_mut(), &input, radius, input.seed.wrapping_add(attempt)).simulate(&mut app, steps)
        })
        .ok_or(SimulationError::DidNotSettle)?;
    CACHED_APP.set(Some((key, app)));
    Ok(recording)
}

/// Radius of the largest die, or `None` if the input cannot be simulated.
fn validate_input(input: &SimulationInput) -> Option<f32> {
    let SimulationInput { arena, kinds, colliders, orientations, gravity, .. } = input;
    let valid = (1..=MAX_DICE_PER_ROLL).contains(&kinds.len())
        && kinds.len() == colliders.len()
        && kinds.iter().all(|kind| !orientations.faces(*kind).is_empty())
        && arena.center.is_finite()
        && arena.size.is_finite()
        && gravity.is_finite()
        && gravity.y < 0.0
        && arena.tuning().iter().all(|value| value.is_finite() && *value >= 0.0);
    let radius = colliders.iter().try_fold(0.0_f32, |radius, collider| Some(radius.max(bounding_radius(collider)?)))?;
    (valid && arena.size.min_element() > radius * 2.1).then_some(radius)
}

/// Farthest reach of a collider from its origin; `None` if it is flat or not finite.
fn bounding_radius(collider: &Collider) -> Option<f32> {
    let bounds = collider.aabb(Vec3::ZERO, Quat::IDENTITY, 0.0);
    let extent = bounds.min.abs().max(bounds.max.abs());
    let sphere = collider.shape_scaled().compute_local_bounding_sphere();
    let radius = sphere.center.length() + sphere.radius;
    (extent.is_finite() && extent.min_element() > 0.0 && radius.is_finite()).then_some(radius)
}

fn simulation_app(AppKey { center, size, gravity }: AppKey) -> App {
    let step = Duration::from_secs_f64(1.0 / STEPS_PER_SECOND as f64);
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, PhysicsPlugins::default()))
        .add_message::<AssetEvent<Mesh>>()
        .init_resource::<Assets<Mesh>>()
        .insert_resource(Gravity(gravity))
        // Async tree tasks would wait on the pool that may already be full of simulations.
        .insert_resource(ColliderTreeOptimization { use_compute_task: false, ..default() })
        .insert_resource(Time::<Fixed>::from_hz(STEPS_PER_SECOND as f64))
        .insert_resource(TimeUpdateStrategy::ManualDuration(step));
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(size.x + 1.0, 0.5, size.z + 1.0),
        Transform::from_translation(center + Vec3::NEG_Y * 0.25),
        Friction::new(1.0 / DIE_GRIP).with_combine_rule(CoefficientCombine::Multiply),
    ));
    // Walls outgrow the arena so that a stacked handful cannot fly over them.
    let height = size.y * 4.0;
    let half = size * 0.5;
    for sign in [-1.0, 1.0] {
        for (position, extent) in [
            (Vec3::new(sign * (half.x + 0.25), height * 0.5, 0.0), Vec3::new(0.5, height, size.z)),
            (Vec3::new(0.0, height * 0.5, sign * (half.z + 0.25)), Vec3::new(size.x, height, 0.5)),
        ] {
            app.world_mut().spawn((
                RigidBody::Static,
                Collider::cuboid(extent.x, extent.y, extent.z),
                Transform::from_translation(center + position),
                Friction::new(WALL_FRICTION).with_combine_rule(CoefficientCombine::Multiply),
                Restitution::new(WALL_RESTITUTION).with_combine_rule(CoefficientCombine::Max),
            ));
        }
    }
    app.finish();
    app.cleanup();
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
    app.update();
    app
}

#[derive(QueryData)]
#[query_data(mutable)]
struct Body {
    position: &'static Position,
    rotation: &'static Rotation,
    velocity: &'static mut LinearVelocity,
    spin: &'static mut AngularVelocity,
    linear_damping: &'static mut LinearDamping,
    angular_damping: &'static mut AngularDamping,
}

/// Progress of one die toward rest.
struct Die {
    entity: Entity,
    /// Velocity after the previous step.
    velocity: Vec3,
    /// Consecutive steps spent nearly still.
    quiet_steps: usize,
    /// How often it had to be tipped over.
    tips: u8,
    latest_hit: Option<Hit>,
}

/// Where to find a recorded impact, and when it began.
#[derive(Clone, Copy)]
struct Hit {
    step: usize,
    impact: usize,
}

/// One attempt at a throw, recorded as it runs.
struct Throw<'a> {
    input: &'a SimulationInput,
    radius: f32,
    /// How fast things fall compared with [`REFERENCE_GRAVITY`]; at 0.5 a throw plays out at half speed.
    tempo: f32,
    random: StdRng,
    dice: Vec<Die>,
    impacts: Vec<RecordedImpact>,
    positions: Vec<Vec3>,
    rotations: Vec<Quat>,
}

impl<'a> Throw<'a> {
    fn new(world: &mut World, input: &'a SimulationInput, radius: f32, seed: u64) -> Self {
        let mut random = StdRng::seed_from_u64(seed);
        let launches = launches(&input.arena, input.kinds.len(), radius, &mut random);
        Self {
            input,
            radius,
            tempo: (-input.gravity.y / radius / REFERENCE_GRAVITY).sqrt().clamp(0.2, 5.0),
            random,
            impacts: Vec::new(),
            positions: launches.iter().map(|launch| launch.position).collect(),
            rotations: launches.iter().map(|launch| launch.rotation).collect(),
            dice: launches
                .into_iter()
                .zip(&input.colliders)
                .map(|(launch, collider)| Die {
                    velocity: launch.velocity,
                    entity: spawn_die(world, &input.arena, collider.clone(), launch),
                    quiet_steps: 0,
                    tips: 0,
                    latest_hit: None,
                })
                .collect(),
        }
    }

    /// Runs until every die lies flat, then clears the table for the next attempt.
    fn simulate(mut self, app: &mut App, max_steps: usize) -> Option<RecordedThrow> {
        let mut bodies = app.world_mut().query::<Body>();
        let max_steps = (max_steps as f32 / self.tempo) as usize;
        let mut settled = Some(false);
        for step in 1..=max_steps {
            app.update();
            settled = self.record_step(app.world_mut(), &mut bodies, step);
            if settled != Some(false) {
                break;
            }
        }
        for die in &self.dice {
            app.world_mut().despawn(die.entity);
        }
        if settled? { self.finish() } else { None }
    }

    /// Records and steers every die after a physics step. True once all of them lie still,
    /// `None` if one fell out of the arena.
    fn record_step(&mut self, world: &mut World, bodies: &mut QueryState<Body>, step: usize) -> Option<bool> {
        let elapsed = step as f32 * STEP_SECONDS * self.tempo;
        let braking = (elapsed - BRAKE_START).max(0.0) * self.tempo;
        let flat_enough = if elapsed < WEDGED_AFTER { FLAT } else { NEARLY_FLAT };
        let mut settled = true;
        for idx in 0..self.dice.len() {
            let mut body = bodies.get_mut(world, self.dice[idx].entity).ok()?;
            let (position, rotation) = (body.position.0, body.rotation.0);
            let height = position.y - self.input.arena.center.y;
            if !position.is_finite() || !rotation.is_finite() || height < -self.radius {
                return None;
            }
            self.positions.push(position);
            self.rotations.push(rotation);
            self.note_impact(idx, step, body.velocity.0);

            let top = self.top_direction(idx, rotation);
            let flat = top.y >= flat_enough;
            let slow = body.velocity.length_squared() < (STILL_VELOCITY * self.tempo).powi(2)
                && body.spin.length_squared() < (STILL_SPIN * self.tempo).powi(2);
            // Braking a die balanced on an edge would hide that it is still falling.
            let brake = if slow && !flat { 0.0 } else { braking };
            self.set_damping(&mut body, height < self.radius * 1.05, flat, brake);

            let die = &mut self.dice[idx];
            die.quiet_steps = if slow { die.quiet_steps + 1 } else { 0 };
            if flat {
                settled &= die.quiet_steps >= REST_STEPS;
                continue;
            }
            settled = false;
            if die.quiet_steps >= (PROPPED_STEPS as f32 / self.tempo) as usize {
                self.tip_over(idx, step, top, &mut body);
            }
        }
        Some(settled)
    }

    /// Records a sudden change in the speed of a die as a hit.
    fn note_impact(&mut self, idx: usize, step: usize, velocity: Vec3) {
        let die = &mut self.dice[idx];
        let change = velocity - die.velocity - self.input.gravity * STEP_SECONDS;
        die.velocity = velocity;
        let speed = change.length() / (self.radius * self.tempo);
        let strength = f32::inverse_lerp(SOFTEST_IMPACT, HARDEST_IMPACT, speed).min(1.0);
        if strength <= 0.0 {
            return;
        }
        match die.latest_hit {
            Some(hit) if step - hit.step < IMPACT_STEPS => {
                let impact = &mut self.impacts[hit.impact];
                impact.strength = impact.strength.max(strength);
            }
            _ => {
                let upward = change.y > change.length() * 0.6;
                let surface = if upward { ImpactSurface::Table } else { ImpactSurface::Dice };
                die.latest_hit = Some(Hit { step, impact: self.impacts.len() });
                self.impacts.push(RecordedImpact { time: step as f32 * STEP_SECONDS, body: idx, strength, surface });
            }
        }
    }

    /// Lets a die fly freely, roll on the table, and brake once `brake` seconds have built up.
    fn set_damping(&self, body: &mut BodyItem, on_table: bool, flat: bool, brake: f32) {
        let physics = &self.input.arena.physics;
        let (linear, angular) = if on_table {
            let pivots = flat && body.spin.y.abs() > body.spin.length() * 0.9;
            let pivot_damping = if pivots { PIVOT_DAMPING } else { 0.0 };
            (
                physics.linear_damping + LINEAR_BRAKE * brake,
                physics.angular_damping + ANGULAR_BRAKE * brake + pivot_damping,
            )
        } else {
            (physics.linear_damping * AIR_DAMPING, physics.angular_damping * AIR_DAMPING)
        };
        body.linear_damping.0 = linear;
        body.angular_damping.0 = angular;
    }

    /// Tips a propped die toward its nearest face while sliding it away from what holds it up.
    fn tip_over(&mut self, idx: usize, step: usize, top: Vec3, body: &mut BodyItem) {
        let position = body.position.0;
        let crowding: Vec3 = self.positions[(step - 1) * self.dice.len()..][..self.dice.len()]
            .iter()
            .map(|neighbor| (position - *neighbor).with_y(0.0))
            .filter(|offset| offset.length() < self.radius * 2.1)
            .map(Vec3::normalize_or_zero)
            .sum();
        let arena = &self.input.arena;
        let inward = -((position - arena.center) / (arena.size * 0.5)).with_y(0.0);
        let mut stray = || random_unit(&mut self.random);
        let escape = (crowding + inward * 1.5 + stray().with_y(0.0) * 0.5).normalize_or_zero();
        let toward_face = top.cross(Vec3::Y).normalize_or_zero() + stray() * 0.3;

        // A die that stays wedged is pushed harder each time.
        let die = &mut self.dice[idx];
        let pace = self.tempo * (1.0 + die.tips as f32 * 0.4).min(3.0);
        die.tips = die.tips.saturating_add(1);
        die.quiet_steps = 0;
        body.spin.0 = toward_face * 4.0 * pace;
        body.velocity.0 = (escape * 3.0 + Vec3::Y * 1.5) * self.radius * pace;
        die.velocity = body.velocity.0;
    }

    /// World direction of the labeled face of die `idx` that points most upward.
    fn top_direction(&self, idx: usize, rotation: Quat) -> Vec3 {
        let face = self.input.orientations.top_face(self.input.kinds[idx], rotation);
        face.map_or(Vec3::Y, |face| rotation * face.direction)
    }

    /// Lays every die exactly flat and drops the still frames at the end; `None` if a die left the arena.
    fn finish(mut self) -> Option<RecordedThrow> {
        let bodies = self.dice.len();
        let last = self.positions.len() / bodies - 1;
        let mut final_frame = 0;
        for body in 0..bodies {
            let at = |frame: usize| frame * bodies + body;
            let (position, rotation) = (self.positions[at(last)], self.rotations[at(last)]);
            let leveling = Quat::from_rotation_arc(self.top_direction(body, rotation), Vec3::Y);
            let bounds = self.input.colliders[body].aabb(position, leveling * rotation, 0.0);
            if !inside_arena(&self.input.arena, bounds) {
                return None;
            }
            // A die lying on top of another keeps its height.
            let gap = self.input.arena.center.y - bounds.min.y;
            let lift = if gap.abs() < 0.12 { gap } else { 0.0 };
            let moving = |frame| {
                self.positions[at(frame)].distance_squared(position) > 0.005 * 0.005
                    || self.rotations[at(frame)].angle_between(rotation) > 0.01
            };
            let rest = (0..=last).rev().find(|frame| moving(*frame)).map_or(0, |frame| (frame + 1).min(last));
            for frame in rest.saturating_sub(FINISH_STEPS)..=last {
                if frame >= rest {
                    (self.positions[at(frame)], self.rotations[at(frame)]) = (position, rotation);
                }
                let amount = ((frame + FINISH_STEPS - rest) as f32 / FINISH_STEPS as f32).smoothstep(0.0, 1.0);
                let turn = Quat::IDENTITY.slerp(leveling, amount);
                self.positions[at(frame)] += Vec3::Y * lift * amount;
                self.rotations[at(frame)] = (turn * self.rotations[at(frame)]).normalize();
            }
            final_frame = final_frame.max(rest);
        }
        self.positions.truncate((final_frame + 1) * bodies);
        self.rotations.truncate((final_frame + 1) * bodies);
        Some(RecordedThrow {
            kinds: self.input.kinds.clone(),
            impacts: self.impacts.into(),
            positions: self.positions.into(),
            rotations: self.rotations.into(),
        })
    }
}

fn spawn_die(world: &mut World, arena: &SimulationArena, collider: Collider, launch: Launch) -> Entity {
    let physics = &arena.physics;
    world
        .spawn((
            RigidBody::Dynamic,
            collider,
            Transform::from_translation(launch.position).with_rotation(launch.rotation),
            LinearVelocity(launch.velocity),
            AngularVelocity(launch.spin),
            Restitution::new(physics.restitution).with_combine_rule(CoefficientCombine::Max),
            Friction::new(physics.friction * DIE_GRIP).with_combine_rule(CoefficientCombine::Multiply),
            AngularDamping(physics.angular_damping * AIR_DAMPING),
            LinearDamping(physics.linear_damping * AIR_DAMPING),
            SleepingDisabled,
        ))
        .id()
}

fn inside_arena(arena: &SimulationArena, bounds: ColliderAabb) -> bool {
    let half = arena.size * 0.5;
    let low = arena.center - half.with_y(0.0) - 0.05;
    let high = arena.center + Vec3::new(half.x + 0.05, arena.size.y, half.z + 0.05);
    bounds.min.cmpge(low).all() && bounds.max.cmple(high).all()
}

#[cfg(test)]
mod tests {
    use super::super::orientations::load_orientations_from_bytes;
    use super::*;

    fn cube_input() -> SimulationInput {
        SimulationInput {
            arena: SimulationArena::default(),
            kinds: vec![DieKind::D6],
            colliders: vec![Collider::cuboid(1.0, 1.0, 1.0)],
            orientations: load_orientations_from_bytes(
                br#"{"extras":{"dice_orientations":{"d6":{
                "1":[0,1,0],"2":[1,0,0],"3":[0,0,1],"4":[0,0,-1],"5":[-1,0,0],"6":[0,-1,0]
            }}}}"#,
            ),
            gravity: Vec3::new(0.0, -23.1, 0.0),
            seed: 1234,
        }
    }

    #[test]
    fn rejects_empty_and_invalid_input() {
        let mut input = cube_input();
        input.kinds.clear();
        assert!(matches!(simulate_throw(input), Err(SimulationError::InvalidInput)));
        let mut input = cube_input();
        input.arena.size.x = f32::NAN;
        assert!(matches!(simulate_throw(input), Err(SimulationError::InvalidInput)));
    }

    #[test]
    fn reused_app_repeats_the_same_throw() {
        let input = cube_input();
        let radius = validate_input(&input).expect("valid input");
        let SimulationArena { center, size, .. } = input.arena;
        let mut app = simulation_app(AppKey { center, size, gravity: input.gravity });
        let [first, second] = [(); 2].map(|_| {
            let throw = Throw::new(app.world_mut(), &input, radius, input.seed);
            throw.simulate(&mut app, MAX_STEPS).expect("attempt settles")
        });
        assert_eq!(first.positions, second.positions);
        assert_eq!(first.rotations, second.rotations);
    }

    #[test]
    fn simulations_filling_the_async_pool_complete() {
        use bevy::tasks::{AsyncComputeTaskPool, TaskPool, futures::check_ready};
        use std::time::Instant;
        let pool = AsyncComputeTaskPool::get_or_init(TaskPool::default);
        let mut tasks: Vec<_> =
            (0..pool.thread_num()).map(|_| pool.spawn(async { simulate_throw(cube_input()).is_ok() })).collect();
        let deadline = Instant::now() + Duration::from_secs(30);
        while let Some(task) = tasks.last_mut() {
            match check_ready(task) {
                Some(settled) => {
                    assert!(settled);
                    tasks.pop();
                }
                None => {
                    assert!(Instant::now() < deadline, "simulations starved the pool");
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    fn cached_size() -> Option<Vec3> {
        CACHED_APP.with_borrow(|cached| cached.as_ref().map(|(key, _)| key.size))
    }

    #[test]
    fn cached_app_matches_a_fresh_one_and_rebuilds_for_a_new_arena() {
        assert!(cached_size().is_none());
        let fresh = simulate_throw(cube_input()).expect("fresh app settles");
        assert_eq!(cached_size(), Some(cube_input().arena.size));
        let mut crowded = cube_input();
        crowded.kinds = vec![DieKind::D6; 8];
        crowded.colliders = vec![Collider::cuboid(1.0, 1.0, 1.0); 8];
        simulate_throw(crowded).expect("crowded throw settles");
        let reused = simulate_throw(cube_input()).expect("cached app settles");
        assert_eq!(fresh.positions, reused.positions);
        assert_eq!(fresh.rotations, reused.rotations);
        let mut resized = cube_input();
        resized.arena.size.x += 2.0;
        let size = resized.arena.size;
        simulate_throw(resized).expect("resized arena settles");
        assert_eq!(cached_size(), Some(size));
    }

    #[test]
    fn headless_cube_settles_and_records_inside_arena() {
        let recording = simulate_throw(cube_input()).expect("cube settles");
        assert!(recording.frame_count() > 1);
        assert_eq!(recording.positions.len(), recording.rotations.len());
        let (position, rotation) = recording.pose(0, recording.duration()).expect("final pose");
        assert!((position.y - 0.5).abs() < 1e-3, "rests at {}", position.y);
        let top = cube_input().orientations.top_face(DieKind::D6, rotation).expect("top face").direction;
        assert!((rotation * top).y > 0.99999);
    }

    #[test]
    fn impacts_are_ordered_and_follow_the_first_fall() {
        let recording = simulate_throw(cube_input()).expect("cube settles");
        let first = recording.impacts.first().expect("the die hits the table");
        assert_eq!(first.surface, ImpactSurface::Table);
        let (position, _) = recording.pose(0, first.time).expect("pose at impact");
        assert!(position.y < 1.0, "first hit is {} above the table", position.y);
        assert!(recording.impacts.is_sorted_by_key(|impact| impact.time));
        assert!(recording.impacts.iter().all(|impact| impact.strength > 0.0 && impact.strength <= 1.0));
        assert!(recording.impacts.iter().all(|impact| impact.time <= recording.duration() + STEP_SECONDS));
    }

    #[test]
    fn throws_travel_and_settle_briskly_at_any_gravity() {
        for gravity in [-60.0_f32, -23.1, -9.81] {
            for seed in 0..5 {
                let mut input = cube_input();
                input.gravity.y = gravity;
                input.seed = seed;
                let recording = simulate_throw(input).expect("cube settles");
                let start = recording.pose(0, 0.0).expect("first pose").0;
                let end = recording.pose(0, recording.duration()).expect("final pose").0;
                assert!(
                    start.with_y(0.0).distance(end.with_y(0.0)) > 1.0,
                    "gravity {gravity} seed {seed} went nowhere"
                );
                assert!(recording.duration() < 8.0, "gravity {gravity} seed {seed} took {}", recording.duration());
            }
        }
    }
}
