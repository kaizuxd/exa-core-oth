use std::collections::{HashMap, HashSet};

use pumpkin_plugin_api::Server;
use pumpkin_plugin_api::common::BlockPos;
use pumpkin_plugin_api::player::Player;
use serde::{Deserialize, Serialize};

/// Компактный целочисленный ключ блока (`Copy + Eq + Hash + Ord + Serialize`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub struct BlockKey {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockKey {
    #[must_use]
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    #[must_use]
    pub fn from_position(pos: (f64, f64, f64)) -> Self {
        Self {
            x: pos.0.floor() as i32,
            y: pos.1.floor() as i32,
            z: pos.2.floor() as i32,
        }
    }

    #[must_use]
    pub const fn chunk(self) -> ChunkKey {
        ChunkKey::from_block(self.x, self.z)
    }

    #[must_use]
    pub const fn offset(self, dx: i32, dy: i32, dz: i32) -> Self {
        Self {
            x: self.x.saturating_add(dx),
            y: self.y.saturating_add(dy),
            z: self.z.saturating_add(dz),
        }
    }

    #[must_use]
    pub const fn distance_squared(self, other: Self) -> i64 {
        let dx = (self.x as i64) - (other.x as i64);
        let dy = (self.y as i64) - (other.y as i64);
        let dz = (self.z as i64) - (other.z as i64);
        dx * dx + dy * dy + dz * dz
    }

    #[must_use]
    pub fn distance(self, other: Self) -> f64 {
        (self.distance_squared(other) as f64).sqrt()
    }
}

impl From<BlockPos> for BlockKey {
    fn from(pos: BlockPos) -> Self {
        Self {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        }
    }
}

impl From<BlockKey> for BlockPos {
    fn from(pos: BlockKey) -> Self {
        Self {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        }
    }
}

/// Компактный ключ чанка `(x >> 4, z >> 4)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub struct ChunkKey {
    pub x: i32,
    pub z: i32,
}

impl ChunkKey {
    #[must_use]
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    #[must_use]
    pub const fn from_block(x: i32, z: i32) -> Self {
        Self {
            x: x >> 4,
            z: z >> 4,
        }
    }

    #[must_use]
    pub fn from_pos(x: f64, z: f64) -> Self {
        Self::from_block(x.floor() as i32, z.floor() as i32)
    }

    /// Возвращает все чанки, пересекаемые квадратом радиуса `radius` вокруг `center`.
    #[must_use]
    pub fn in_radius(center: BlockKey, radius: i32) -> Vec<Self> {
        let r = radius.max(0);
        let min_c = Self::from_block(center.x.saturating_sub(r), center.z.saturating_sub(r));
        let max_c = Self::from_block(center.x.saturating_add(r), center.z.saturating_add(r));
        let mut out = Vec::new();
        for cx in min_c.x..=max_c.x {
            for cz in min_c.z..=max_c.z {
                out.push(Self::new(cx, cz));
            }
        }
        out
    }
}

/// Полная позиция игрока/точки с миром и поворотом камеры (`Serialize, Deserialize`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExaPos {
    pub world: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

impl ExaPos {
    #[must_use]
    pub fn new(
        world: impl Into<String>,
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
    ) -> Self {
        Self {
            world: world.into(),
            x,
            y,
            z,
            yaw,
            pitch,
        }
    }

    /// Снимает текущую позицию, мир и поворот с `Player`.
    #[must_use]
    pub fn from_player(player: &Player) -> Self {
        let (x, y, z) = player.get_position();
        Self {
            world: player.get_world().get_name(),
            x,
            y,
            z,
            yaw: player.get_yaw(),
            pitch: player.get_pitch(),
        }
    }

    #[must_use]
    pub const fn position(&self) -> (f64, f64, f64) {
        (self.x, self.y, self.z)
    }

    #[must_use]
    pub fn block_key(&self) -> BlockKey {
        BlockKey::from_position(self.position())
    }

    #[must_use]
    pub fn chunk_key(&self) -> ChunkKey {
        ChunkKey::from_pos(self.x, self.z)
    }

    #[must_use]
    pub fn distance_squared(&self, other: &Self) -> Option<f64> {
        if self.world != other.world {
            return None;
        }
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        let dz = self.z - other.z;
        Some(dx * dx + dy * dy + dz * dz)
    }

    /// Телепортирует игрока в эту позицию (возвращает `false`, если мир не найден).
    pub async fn teleport(&self, server: &Server, player: &Player) -> bool {
        let Some(world) = server.get_world_by_name(&self.world) else {
            return false;
        };
        player
            .teleport(self.position(), Some(self.yaw), Some(self.pitch), world)
            .await;
        true
    }
}

/// Нормированный кубоидный регион в мире (`min <= max` по всем осям).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuboidRegion {
    pub world: String,
    pub min: BlockKey,
    pub max: BlockKey,
}

impl CuboidRegion {
    #[must_use]
    pub fn new(world: impl Into<String>, a: BlockKey, b: BlockKey) -> Self {
        Self {
            world: world.into(),
            min: BlockKey::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: BlockKey::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    #[must_use]
    pub fn from_radius(world: impl Into<String>, center: BlockKey, radius: i32) -> Self {
        let r = radius.max(0);
        Self::new(
            world,
            center.offset(-r, -r, -r),
            center.offset(r, r, r),
        )
    }

    #[must_use]
    pub fn contains(&self, world: &str, pos: BlockKey) -> bool {
        self.world == world && self.contains_block(pos)
    }

    #[must_use]
    pub const fn contains_block(&self, pos: BlockKey) -> bool {
        pos.x >= self.min.x
            && pos.x <= self.max.x
            && pos.y >= self.min.y
            && pos.y <= self.max.y
            && pos.z >= self.min.z
            && pos.z <= self.max.z
    }

    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.world == other.world && self.intersects_blocks(other)
    }

    #[must_use]
    pub const fn intersects_blocks(&self, other: &Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }

    #[must_use]
    pub const fn volume(&self) -> u64 {
        let dx = (self.max.x as i64 - self.min.x as i64 + 1) as u128;
        let dy = (self.max.y as i64 - self.min.y as i64 + 1) as u128;
        let dz = (self.max.z as i64 - self.min.z as i64 + 1) as u128;
        let prod = dx * dy * dz;
        if prod > u64::MAX as u128 {
            u64::MAX
        } else {
            prod as u64
        }
    }

    #[must_use]
    pub fn chunks(&self) -> Vec<ChunkKey> {
        let cmin = self.min.chunk();
        let cmax = self.max.chunk();
        let mut out = Vec::new();
        for cx in cmin.x..=cmax.x {
            for cz in cmin.z..=cmax.z {
                out.push(ChunkKey::new(cx, cz));
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
struct IndexedItem<T> {
    region: CuboidRegion,
    value: T,
}

/// Пространственный индекс на основе чанков для быстрого поиска по точке, радиусу и кубоиду.
#[derive(Debug, Clone)]
pub struct ChunkSpatialIndex<T> {
    next_id: u64,
    items: HashMap<u64, IndexedItem<T>>,
    worlds: HashMap<String, HashMap<ChunkKey, Vec<u64>>>,
}

impl<T> Default for ChunkSpatialIndex<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ChunkSpatialIndex<T> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_id: 1,
            items: HashMap::new(),
            worlds: HashMap::new(),
        }
    }

    pub fn insert(&mut self, region: CuboidRegion, value: T) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);

        let chunks = region.chunks();
        let world_map = self.worlds.entry(region.world.clone()).or_default();
        for chunk in chunks {
            world_map.entry(chunk).or_default().push(id);
        }

        self.items.insert(id, IndexedItem { region, value });
        id
    }

    /// Удобная вставка точечного объекта (`1x1x1`, например для событий `ExaLog`).
    pub fn insert_point(
        &mut self,
        world: impl Into<String>,
        pos: BlockKey,
        value: T,
    ) -> u64 {
        self.insert(CuboidRegion::new(world, pos, pos), value)
    }

    pub fn remove(&mut self, id: u64) -> Option<T> {
        let removed = self.items.remove(&id)?;
        if let Some(world_map) = self.worlds.get_mut(&removed.region.world) {
            for chunk in removed.region.chunks() {
                if let Some(bucket) = world_map.get_mut(&chunk) {
                    bucket.retain(|&entry_id| entry_id != id);
                    if bucket.is_empty() {
                        world_map.remove(&chunk);
                    }
                }
            }
            if world_map.is_empty() {
                self.worlds.remove(&removed.region.world);
            }
        }
        Some(removed.value)
    }

    /// Возвращает все объекты, чьи регионы содержат точку `(world, pos)`.
    #[must_use]
    pub fn query_at(&self, world: &str, pos: BlockKey) -> Vec<(u64, &T)> {
        let Some(world_map) = self.worlds.get(world) else {
            return Vec::new();
        };
        let Some(ids) = world_map.get(&pos.chunk()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for &id in ids {
            if let Some(entry) = self.items.get(&id)
                && entry.region.contains_block(pos)
            {
                out.push((id, &entry.value));
            }
        }
        out
    }

    /// Быстрый поиск всех объектов, пересекающих куб/сферу радиуса `radius` вокруг `center`.
    #[must_use]
    pub fn query_radius(
        &self,
        world: &str,
        center: BlockKey,
        radius: i32,
        spherical: bool,
    ) -> Vec<(u64, &T)> {
        let search_box = CuboidRegion::from_radius(world, center, radius);
        let candidates = self.query_region(&search_box);
        if !spherical {
            return candidates;
        }
        let r_sq = (radius.max(0) as i64) * (radius.max(0) as i64);
        candidates
            .into_iter()
            .filter(|(id, _)| {
                self.items
                    .get(id)
                    .is_some_and(|e| e.region.min.distance_squared(center) <= r_sq || e.region.contains_block(center) || min_dist_sq_to_region(&e.region, center) <= r_sq)
            })
            .collect()
    }

    /// Быстрый поиск всех объектов, пересекающих заданный `CuboidRegion` (без аллокаций и OOM на больших радиусах).
    #[must_use]
    pub fn query_region(&self, region: &CuboidRegion) -> Vec<(u64, &T)> {
        let Some(world_map) = self.worlds.get(&region.world) else {
            return Vec::new();
        };
        let cmin = region.min.chunk();
        let cmax = region.max.chunk();
        let span_x = (i64::from(cmax.x) - i64::from(cmin.x) + 1).max(0) as u128;
        let span_z = (i64::from(cmax.z) - i64::from(cmin.z) + 1).max(0) as u128;
        let region_chunk_count = span_x.saturating_mul(span_z);

        let mut seen = HashSet::new();
        let mut out = Vec::new();

        if region_chunk_count <= (world_map.len() as u128).saturating_mul(2) {
            for cx in cmin.x..=cmax.x {
                for cz in cmin.z..=cmax.z {
                    let Some(ids) = world_map.get(&ChunkKey::new(cx, cz)) else {
                        continue;
                    };
                    for &id in ids {
                        if seen.insert(id)
                            && let Some(entry) = self.items.get(&id)
                            && entry.region.intersects_blocks(region)
                        {
                            out.push((id, &entry.value));
                        }
                    }
                }
            }
        } else {
            for (chunk, ids) in world_map {
                if chunk.x < cmin.x || chunk.x > cmax.x || chunk.z < cmin.z || chunk.z > cmax.z {
                    continue;
                }
                for &id in ids {
                    if seen.insert(id)
                        && let Some(entry) = self.items.get(&id)
                        && entry.region.intersects_blocks(region)
                    {
                        out.push((id, &entry.value));
                    }
                }
            }
        }
        out
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.worlds.clear();
    }
}

fn min_dist_sq_to_region(region: &CuboidRegion, p: BlockKey) -> i64 {
    let cx = p.x.clamp(region.min.x, region.max.x);
    let cy = p.y.clamp(region.min.y, region.max.y);
    let cz = p.z.clamp(region.min.z, region.max.z);
    BlockKey::new(cx, cy, cz).distance_squared(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_chunks_and_cuboid_math() {
        assert_eq!(BlockKey::new(-1, 64, -17).chunk(), ChunkKey::new(-1, -2));
        let r = CuboidRegion::new("world", BlockKey::new(-5, 0, -5), BlockKey::new(5, 10, 5));
        assert!(r.contains("world", BlockKey::new(0, 5, 0)));
        assert!(!r.contains("world_nether", BlockKey::new(0, 5, 0)));
        assert_eq!(r.volume(), 11 * 11 * 11);
    }

    #[test]
    fn spatial_index_queries_and_removes() {
        let mut index = ChunkSpatialIndex::new();
        let id1 = index.insert(
            CuboidRegion::new("world", BlockKey::new(-10, 0, -10), BlockKey::new(10, 100, 10)),
            "spawn",
        );
        let _id2 = index.insert_point("world", BlockKey::new(200, 64, 200), "far");

        assert_eq!(
            index.query_at("world", BlockKey::new(0, 50, 0)),
            vec![(id1, &"spawn")]
        );
        assert_eq!(
            index.query_radius("world", BlockKey::new(12, 50, 0), 5, true),
            vec![(id1, &"spawn")]
        );
        let huge = index.query_radius("world", BlockKey::new(0, 50, 0), 100_000_000, false);
        assert_eq!(huge.len(), 2);
        assert_eq!(index.remove(id1), Some("spawn"));
        assert!(index.query_at("world", BlockKey::new(0, 50, 0)).is_empty());
    }
}