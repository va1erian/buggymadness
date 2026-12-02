//! Walls: the buggy against the buildings of the towns it drives through,
//! and against the walls of the circuit's structures - tunnel linings,
//! bridge parapets, the barriers closing its side roads.

use super::*;
use crate::world::settlements;

/// Radius of each of the two circles the chassis is taken as, in metres -
/// about half its width, one over each axle.
const HULL_RADIUS: f32 = 1.05;
/// How far ahead of and behind the centre of mass the two circles sit.
const HULL_OFFSET: f32 = 0.95;
/// How much of the speed into a wall comes back out of it.
const RESTITUTION: f32 = 0.2;
/// How much speed along the wall a scrape takes off, per unit of speed into it.
const SCRAPE: f32 = 0.35;

impl Vehicle {
    /// Pushes the buggy out of any building or structure wall it has driven
    /// into, and trades its speed into the wall for a bounce and a scrape - a
    /// wall stops a car, it does not let it through. Reports the speed into
    /// the wall as an impact.
    pub(super) fn collide_buildings(&mut self, terrain: &Terrain) {
        let towns = terrain.towns();
        let walls = &terrain.structures().walls;
        if towns.is_empty() && walls.len() == 0 {
            return;
        }
        let forward = self.forward();
        let ahead = Vec2::new(forward.x, forward.z).normalize_or_zero() * HULL_OFFSET;
        for offset in [ahead, -ahead] {
            let centre = Vec2::new(self.pos.x, self.pos.z) + offset;
            let Some(hit) = settlements::contact(towns, centre, self.pos.y, HULL_RADIUS)
                .or_else(|| walls.contact(centre, self.pos.y, HULL_RADIUS))
            else {
                continue;
            };
            self.pos.x += hit.normal.x * hit.depth;
            self.pos.z += hit.normal.y * hit.depth;
            let flat = Vec2::new(self.vel.x, self.vel.z);
            let into = flat.dot(hit.normal);
            if into < 0.0 {
                let along = flat - hit.normal * into;
                let scraped = along * (1.0 - (SCRAPE * -into / along.length().max(1.0)).min(0.8));
                let out = scraped - hit.normal * into * RESTITUTION;
                self.vel.x = out.x;
                self.vel.z = out.y;
                // Spin from hitting a wall off-centre, damped rather than
                // added to, so a glancing blow does not send the car spinning.
                self.ang_vel.y *= 0.6;
                self.last_impact = self.last_impact.max(-into);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PHYSICS_DT;

    /// Driven flat out at a house's front wall from across the street, the
    /// buggy ends up against the wall, not inside the house.
    #[test]
    fn a_buggy_driven_at_a_wall_stops_at_it() {
        let terrain = Terrain::new(2);
        let tuning = Tuning::default();
        // Wide enough to aim at, with level ground across the street in
        // front of it - the test is of the wall, not of climbing a bank.
        let level = |b: &&crate::world::settlements::Building| {
            let foot = |d: f32| {
                let p = b.centre + b.front * (b.half.y + d);
                terrain.height(p.x, p.y)
            };
            (foot(9.0) - foot(1.0)).abs() < 0.6
        };
        let building = terrain
            .towns()
            .iter()
            .flat_map(|town| &town.buildings)
            .filter(|b| b.half.x > 4.0)
            .find(level)
            .expect("a building wide enough to aim at, on level ground")
            .clone();
        let start = building.centre + building.front * (building.half.y + 9.0);
        let towards = -building.front;
        let mut vehicle = Vehicle::new(
            Vec3::new(start.x, terrain.height(start.x, start.y) + 1.1, start.y),
            heading_towards(towards.x, towards.y),
        );
        let throttle = Controls {
            throttle: 1.0,
            ..Controls::default()
        };
        let mut hit = 0.0f32;
        for _ in 0..(4.0 / PHYSICS_DT) as usize {
            vehicle.step(&terrain, &tuning, throttle, PHYSICS_DT);
            hit = hit.max(vehicle.last_impact);
        }
        let at = Vec2::new(vehicle.pos.x, vehicle.pos.z);
        let into = (building.centre - at).dot(-towards) + building.half.y;
        assert!(
            building.contact(at, 0.0).is_none(),
            "the buggy drove {into:.1} m into the building"
        );
        assert!(hit > 1.0, "the buggy never hit the wall");
    }

    /// Driven flat out down a closed side road at its barrier, the buggy
    /// stops at the barrier rather than driving on past it.
    #[test]
    fn a_buggy_driven_at_a_fork_barrier_stops_at_it() {
        let terrain = Terrain::new(3);
        let fork = &terrain.structures().forks[0];
        let barrier = fork.closure();
        let start = &fork.sections[fork.closure.saturating_sub(12)];
        let towards = (barrier.pos - start.pos).normalize();
        let mut vehicle = Vehicle::new(
            Vec3::new(
                start.pos.x,
                terrain.height(start.pos.x, start.pos.y) + 1.1,
                start.pos.y,
            ),
            heading_towards(towards.x, towards.y),
        );
        let throttle = Controls {
            throttle: 1.0,
            ..Controls::default()
        };
        let mut hit = 0.0f32;
        for _ in 0..(5.0 / PHYSICS_DT) as usize {
            vehicle.step(&terrain, &tuning(), throttle, PHYSICS_DT);
            hit = hit.max(vehicle.last_impact);
        }
        let at = Vec2::new(vehicle.pos.x, vehicle.pos.z);
        let past = (at - barrier.pos).dot(towards);
        assert!(past < 0.0, "the buggy got {past:.1} m past the barrier");
        assert!(hit > 1.0, "the buggy never hit the barrier");
    }

    fn tuning() -> Tuning {
        Tuning::default()
    }
}
