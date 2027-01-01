//! A body that nothing holds up any more: every limb falls, bumps into things and hangs on the next one.

use glam::{Quat, Vec3};
use rapier3d::prelude::{
    ColliderBuilder, GenericJointBuilder, Group, InteractionGroups, InteractionTestMode,
    JointAxesMask, JointAxis, PhysicsWorld, Pose, RigidBodyBuilder, RigidBodyHandle, Rotation,
    Vector,
};

use crate::{
    limbs::{Hinge, Limbs},
    physics::STEP,
};

/// What limbs are, so that those who walk don't stumble over them.
pub const LIMBS: Group = Group::GROUP_3;
/// No hit throws a body faster than this, in meters and in radians per second.
const FASTEST: f32 = 15.0;
/// How heavy a body is, in kilograms.
const MASS: f32 = 75.0;

/// Where something is, and how it is turned.
type Place = (Vec3, Quat);

/// One body that lies or falls.
pub struct Ragdoll {
    limbs: Vec<RigidBodyHandle>,
    /// The ends of each limb and how thick it is, to know how low it is.
    shapes: Vec<([Vec3; 2], f32)>,
    /// For how many steps it has hardly moved.
    calm: u32,
    /// Physics moved the object before it collapsed, and does again when it gets up.
    pub falls: bool,
}

/// Slower than this, in meters per second, a body counts as calm.
const CALM: f32 = 0.2;
/// After so many calm steps it lies still. Joints that pull at each other would tremble for a long time.
const CALM_STEPS: u32 = 30;
/// How much joints slow limbs down, as muscles and skin do.
const STIFF: f32 = 1.0;
const DAMPING: f32 = 1.5;

fn vector(from: Vec3) -> Vector {
    Vector::from_array(from.to_array())
}

fn turned(from: Quat) -> Rotation {
    Rotation::from_array(from.to_array())
}

impl Ragdoll {
    /// `places` is where the limbs are, `before` where they were one step ago, and `size` how large the
    /// object is against its piece.
    pub fn new(
        world: &mut PhysicsWorld,
        limbs: &Limbs,
        places: &[Place],
        before: &[Place],
        size: f32,
    ) -> Self {
        // Crowds would push them around all the time.
        let others = !Group::GROUP_2;
        let groups = InteractionGroups::new(LIMBS, others, InteractionTestMode::And);
        let mut handles: Vec<RigidBodyHandle> = Vec::new();
        let mut shapes = Vec::new();
        for ((limb, &(at, turn)), before) in limbs.0.iter().zip(places).zip(before) {
            let way = ((at - before.0) / STEP).clamp_length_max(FASTEST);
            let spun = turn * before.1.inverse();
            let spun = if spun.w < 0.0 { -spun } else { spun };
            let spin = (spun.normalize().to_scaled_axis() / STEP).clamp_length_max(FASTEST);
            let body = RigidBodyBuilder::dynamic()
                .pose(Pose::from_parts(vector(at), turned(turn)))
                .linvel(vector(way))
                .angvel(vector(spin))
                .linear_damping(0.1)
                .angular_damping(DAMPING)
                .additional_solver_iterations(4)
                .ccd_enabled(true);
            let body = world.bodies.insert(body);
            let (ends, radius) = (limb.ends.map(|end| end * size), limb.radius * size);
            let collider =
                ColliderBuilder::capsule_from_endpoints(vector(ends[0]), vector(ends[1]), radius);
            let collider = collider
                .mass(MASS * limb.share)
                .friction(0.9)
                .restitution(0.0)
                .collision_groups(groups);
            (world.colliders).insert_with_parent(collider, body, &mut world.bodies);
            if let Some(on) = limb.on {
                let joint = joint(limb.hinge, limb.joint, places[on], (at, turn));
                world.insert_impulse_joint(handles[on], body, joint);
            }
            // Limbs close to each other overlap as soon as they bend, and would push each other away.
            let hangs_on = |limb: usize| limbs.0[limb].on;
            for (other, &handle) in handles.iter().enumerate() {
                let is_beside = hangs_on(other) == limb.on;
                let is_above = limb.on.and_then(hangs_on) == Some(other);
                if is_beside || is_above {
                    let apart = GenericJointBuilder::new(JointAxesMask::empty());
                    world.insert_impulse_joint(handle, body, apart.contacts_enabled(false));
                }
            }
            handles.push(body);
            shapes.push((ends, radius));
        }
        Self {
            limbs: handles,
            shapes,
            calm: 0,
            falls: false,
        }
    }

    pub fn places(&self, world: &PhysicsWorld) -> Vec<Place> {
        let place = |handle: &RigidBodyHandle| {
            let pose = world.bodies[*handle].position();
            (
                Vec3::from_array(pose.translation.to_array()),
                Quat::from_array(pose.rotation.to_array()),
            )
        };
        self.limbs.iter().map(place).collect()
    }

    /// How low it is at these places.
    pub fn lowest(&self, places: &[Place]) -> f32 {
        let low = places.iter().zip(&self.shapes);
        let low = low.map(|((at, turn), (ends, radius))| {
            let ends = ends.map(|end| (*at + *turn * end).y);
            ends[0].min(ends[1]) - radius
        });
        low.fold(f32::INFINITY, f32::min)
    }

    /// Lets it come to rest. Call it in each step.
    pub fn settle(&mut self, world: &mut PhysicsWorld) {
        if self.rests(world) {
            return;
        }
        let speed = |limb: &RigidBodyHandle| world.bodies[*limb].linvel().length();
        let speed = self.limbs.iter().map(speed).sum::<f32>() / self.limbs.len() as f32;
        self.calm = if speed < CALM { self.calm + 1 } else { 0 };
        for limb in &self.limbs {
            let body = &mut world.bodies[*limb];
            body.set_angular_damping(DAMPING + self.calm as f32 * 0.5);
            if self.calm > CALM_STEPS {
                body.sleep();
            }
        }
    }

    /// If nothing of it moves any more.
    fn rests(&self, world: &PhysicsWorld) -> bool {
        (self.limbs.iter()).all(|limb| world.bodies[*limb].is_sleeping())
    }

    /// A short hit, in kilograms times meters per second, for all of it.
    pub fn push(&self, world: &mut PhysicsWorld, push: Vec3) {
        let mass = |handle: &RigidBodyHandle| world.bodies[*handle].mass();
        let whole: f32 = self.limbs.iter().map(mass).sum();
        for limb in &self.limbs {
            let body = &mut world.bodies[*limb];
            body.apply_impulse(vector(push * (body.mass() / whole.max(1e-6))), true);
        }
    }

    pub fn remove(self, world: &mut PhysicsWorld) {
        for limb in self.limbs {
            world.remove_body_with_colliders(limb, true);
        }
    }
}

fn joint(hinge: Hinge, frames: [Quat; 2], on: Place, own: Place) -> GenericJointBuilder {
    let (first, second) = (on.1 * frames[0], own.1 * frames[1]);
    // How far it is turned already. An animation can turn it further than a limb can go by itself, and then
    // it would snap back.
    let now = first.inverse() * second;
    let now = if now.w < 0.0 { -now } else { now };
    let now = now.normalize().to_scaled_axis();
    let anchor = on.1.inverse() * (own.0 - on.0);
    let limits = match hinge {
        Hinge::One { most } => [[0.0, most], [-0.05, 0.05], [-0.05, 0.05]],
        Hinge::All { swing, twist } => [[-twist, twist], [-swing, swing], [-swing, swing]],
    };
    let mut joint = GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES)
        .local_frame1(Pose::from_parts(vector(anchor), turned(frames[0])))
        .local_frame2(Pose::from_parts(Vector::ZERO, turned(frames[1])))
        .contacts_enabled(false);
    let axes = [JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ];
    for axis in axes {
        joint = joint.motor_velocity(axis, 0.0, STIFF);
    }
    for ((axis, [low, high]), now) in axes.into_iter().zip(limits).zip(now.to_array()) {
        joint = joint.limits(axis, [low.min(now - 0.02), high.max(now + 0.02)]);
    }
    joint
}
