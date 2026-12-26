//! What a game client with a physics engine has: a body on four springs, tires that slip, and the other rides around it.
//! The zone server knows nothing of it.

use std::collections::BTreeMap;

use rapier3d::{
    control::{DynamicRayCastVehicleController, WheelTuning},
    prelude::*,
};
use worldsim_core::{EntityId, Lean, Vec3};
use worldsim_navigation::{Geometry, Solid};

/// In seconds: 120 per second.
pub(crate) const STEP: f32 = 1.0 / 120.0;
const GRAVITY: f32 = 9.81;
const MASS: f32 = 1300.0;
/// Of the tires. They hold sideways and forward up to this many times the weight on them.
const GRIP: f32 = 1.0;
const WHEEL: f32 = 0.33;
const SPRING: f32 = 0.35;
/// For one meter, in times the mass, per second and per second.
const STIFFNESS: f32 = 30.0;
/// From the ground to the middle of the body at rest: four springs carry the weight.
const STANDS: f32 = WHEEL + SPRING - GRAVITY / (4.0 * STIFFNESS);
/// Half the height of the body, and how far its middle is above the center of mass.
const HULL: f32 = 0.45;
const ABOVE: f32 = 0.2;
/// From the middle to each axle, in parts of the length.
const AXLE: f32 = 0.3;
const MOST_STEER: f32 = 0.6;
/// Radians per second.
const STEERS: f32 = 2.5;
/// Meters per second, per second.
const BRAKES: f32 = 9.0;

/// What the driver does with hands and feet.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Controls {
    /// Radians, to the left.
    pub(crate) steer: f32,
    /// Meters per second, per second. Below 0, it goes backward.
    pub(crate) push: f32,
    pub(crate) brakes: bool,
}

/// Where a ride is and how it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stance {
    /// The center of mass, brought down by [`STANDS`].
    pub(crate) position: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) heading: f32,
    pub(crate) lean: Lean,
}

pub(crate) struct Vehicle {
    world: PhysicsWorld,
    wheels: DynamicRayCastVehicleController,
    hull: ColliderHandle,
    size: [f32; 2],
    /// The other rides, as the client believes them to be.
    others: BTreeMap<EntityId, (RigidBodyHandle, ColliderHandle)>,
    steer: f32,
}

fn vector(v: Vec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

fn point(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn turned(heading: f32, lean: Lean) -> Rotation {
    Rotation::from_rotation_z(heading)
        * Rotation::from_rotation_y(-lean.pitch)
        * Rotation::from_rotation_x(lean.roll)
}

impl Vehicle {
    /// Stands on the ground of `geometry`, `size` long and wide.
    pub(crate) fn new(geometry: &Geometry, size: [f32; 2], stance: &Stance) -> Self {
        let mut world = PhysicsWorld::new();
        world.gravity = Vector::new(0.0, 0.0, -GRAVITY);
        world.integration_parameters.dt = STEP;
        let solids = geometry.obstacles.iter().map(Solid::mesh);
        for mesh in std::iter::once(&geometry.ground).chain(solids) {
            let vertices = mesh.vertices().iter().copied().map(vector).collect();
            let flags = TriMeshFlags::FIX_INTERNAL_EDGES;
            // It only refuses a mesh without triangles.
            if let Ok(shape) =
                ColliderBuilder::trimesh_with_flags(vertices, mesh.triangles().to_vec(), flags)
            {
                world.colliders.insert(shape.friction(0.5).build());
            }
        }
        let (body, hull) = world.insert(
            RigidBodyBuilder::dynamic()
                .can_sleep(false)
                .ccd_enabled(true),
            hull(size),
        );
        let mut wheels = DynamicRayCastVehicleController::new(body);
        wheels.index_up_axis = 2;
        wheels.index_forward_axis = 0;
        let tuning = WheelTuning {
            suspension_stiffness: STIFFNESS,
            suspension_compression: 3.0,
            suspension_damping: 4.0,
            max_suspension_travel: 0.25,
            side_friction_stiffness: 0.5,
            friction_slip: GRIP,
            max_suspension_force: MASS * 60.0,
        };
        let [length, width] = size;
        for ahead in [AXLE, -AXLE] {
            for left in [0.4, -0.4] {
                wheels.add_wheel(
                    Vector::new(ahead * length, left * width, 0.0),
                    Vector::new(0.0, 0.0, -1.0),
                    Vector::new(0.0, -1.0, 0.0),
                    SPRING,
                    WHEEL,
                    &tuning,
                );
            }
        }
        let mut vehicle = Self {
            world,
            wheels,
            hull,
            size,
            others: BTreeMap::new(),
            steer: 0.0,
        };
        // Rays only find what a step has seen.
        vehicle.world.step();
        vehicle.place(stance);
        vehicle
    }

    fn body(&self) -> &RigidBody {
        &self.world.bodies[self.wheels.chassis]
    }

    /// The way up of the body.
    fn up(&self) -> Vector {
        self.body().rotation() * Vector::Z
    }

    pub(crate) fn stance(&self) -> Stance {
        let body = self.body();
        let ahead = body.rotation() * Vector::X;
        let left = body.rotation() * Vector::Y;
        Stance {
            position: point(body.translation() - Vector::Z * STANDS),
            velocity: point(body.linvel()),
            heading: ahead.y.atan2(ahead.x),
            lean: Lean {
                pitch: ahead.z.clamp(-1.0, 1.0).asin(),
                roll: left.z.atan2(self.up().z),
            },
        }
    }

    /// How far it leans, in degrees.
    pub(crate) fn leans(&self) -> f32 {
        self.up().z.clamp(-1.0, 1.0).acos().to_degrees()
    }

    pub(crate) fn flies(&self) -> bool {
        self.wheels
            .wheels()
            .iter()
            .all(|wheel| !wheel.raycast_info().is_in_contact)
    }

    /// Puts it there. One that leans in no way is laid on the ground, if it is near enough to stand on it.
    pub(crate) fn place(&mut self, stance: &Stance) {
        let at = vector(stance.position);
        let ray = Ray::new(at + Vector::Z, -Vector::Z);
        let filter = QueryFilter::only_fixed();
        let ground = self
            .world
            .cast_ray_and_get_normal(&ray, 1.5, true, filter)
            .map(|(_, hit)| hit.normal)
            .filter(|_| stance.lean == Lean::default())
            .filter(|normal| normal.z > 0.5)
            .unwrap_or(Vector::Z);
        let rotation =
            Rotation::from_rotation_arc(Vector::Z, ground) * turned(stance.heading, stance.lean);
        let body = &mut self.world.bodies[self.wheels.chassis];
        body.set_position(Pose::from_parts(at + Vector::Z * STANDS, rotation), true);
        body.set_linvel(vector(stance.velocity), true);
        body.set_angvel(Vector::ZERO, true);
        self.steer = 0.0;
    }

    /// The client believes that another ride is at `stance`. It weighs as much as this one.
    pub(crate) fn see(&mut self, other: EntityId, stance: &Stance) {
        let at = vector(stance.position) + Vector::Z * STANDS;
        let (body, _) = *self.others.entry(other).or_insert_with(|| {
            let free = RigidBodyBuilder::dynamic()
                .gravity_scale(0.0)
                .can_sleep(false);
            self.world.insert(free, hull(self.size))
        });
        let body = &mut self.world.bodies[body];
        body.set_position(
            Pose::from_parts(at, turned(stance.heading, stance.lean)),
            true,
        );
        body.set_linvel(vector(stance.velocity), true);
        body.set_angvel(Vector::ZERO, true);
    }

    /// Forgets the rides that `keeps` does not hold for.
    pub(crate) fn keep(&mut self, keeps: impl Fn(EntityId) -> bool) {
        let world = &mut self.world;
        self.others.retain(|&id, &mut (body, _)| {
            let stays = keeps(id);
            if !stays {
                world.remove_body(body);
            }
            stays
        });
    }

    pub(crate) fn step(&mut self, controls: Controls) {
        let most = STEERS * STEP;
        let steer = controls.steer.clamp(-MOST_STEER, MOST_STEER);
        self.steer += (steer - self.steer).clamp(-most, most);
        for (number, wheel) in self.wheels.wheels_mut().iter_mut().enumerate() {
            let front = number < 2;
            wheel.steering = if front { self.steer } else { 0.0 };
            wheel.engine_force = if front || controls.brakes {
                0.0
            } else {
                controls.push * MASS / 2.0
            };
            // The engine takes a force, and the brakes the push of one step.
            wheel.brake = if controls.brakes {
                BRAKES * MASS * STEP / 4.0
            } else {
                0.0
            };
        }
        let world = &mut self.world;
        let filter = QueryFilter::default().exclude_rigid_body(self.wheels.chassis);
        let queries = world.broad_phase.as_query_pipeline_mut(
            world.narrow_phase.query_dispatcher(),
            &mut world.bodies,
            &mut world.colliders,
            filter,
        );
        self.wheels.update_vehicle(STEP, queries);
        world.step();
    }

    /// How fast the other rides go, in this engine.
    pub(crate) fn speeds(&self) -> impl Iterator<Item = (EntityId, Vec3)> + '_ {
        self.others
            .iter()
            .map(|(&id, &(body, _))| (id, point(self.world.bodies[body].linvel())))
    }

    /// The other rides that it touches.
    pub(crate) fn touches(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.others
            .iter()
            .filter(|&(_, &(_, other))| {
                self.world
                    .contact_pair(self.hull, other)
                    .is_some_and(ContactPair::has_any_active_contact)
            })
            .map(|(&id, _)| id)
    }
}

/// The box of a ride, whose center of mass is lower than its middle.
fn hull([length, width]: [f32; 2]) -> ColliderBuilder {
    ColliderBuilder::cuboid(length / 2.0, width / 2.0, HULL)
        .translation(Vector::new(0.0, 0.0, ABOVE))
        .mass_properties(MassProperties::new(
            Vector::ZERO,
            MASS,
            MassProperties::from_cuboid(1.0, Vector::new(length / 2.0, width / 2.0, HULL))
                .principal_inertia()
                * (MASS / (length * width * 2.0 * HULL)),
        ))
        .friction(0.3)
        .restitution(0.1)
}
