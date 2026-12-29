use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

const WEEK: usize = 40;
const ALL: u64 = (1 << WEEK) - 1;

#[derive(Deserialize, Serialize)]
pub struct Catalog {
    #[serde(default)]
    pub version: u8,
    pub groups: Vec<Group>,
    pub rooms: Vec<Room>,
    pub teachers: Vec<Teacher>,
    pub lessons: Vec<Lesson>,
    pub warnings: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Group {
    pub code: String,
    pub year: usize,
    pub students: usize,
    #[serde(default)]
    pub building: Option<u8>,
}

#[derive(Clone, Copy, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Kind {
    NoPc,
    Pc,
    GpuPc,
}

#[derive(Deserialize, Serialize)]
pub struct Room {
    pub name: String,
    pub capacity: usize,
    pub kind: Kind,
    pub computer_seats: Option<usize>,
    pub slots: Vec<usize>,
    pub preferred: [Option<usize>; 2],
    #[serde(default)]
    pub building: Option<u8>,
}

#[derive(Deserialize, Serialize)]
pub struct Teacher {
    pub name: String,
    pub note: String,
    pub slots: Vec<usize>,
    #[serde(default)]
    pub building_slots: [Vec<usize>; 2],
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Lesson {
    pub subject: String,
    pub groups: Vec<usize>,
    pub teachers: Vec<usize>,
    pub online: bool,
    pub kind: Kind,
    pub slots: Vec<usize>,
    pub source: String,
    #[serde(default)]
    pub minimum_computers: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub teacher_source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub clarification: String,
}

#[derive(Clone, Copy, Deserialize, FromRow, PartialEq, Serialize)]
pub struct Assignment {
    pub lesson: i64,
    pub slot: i64,
    pub teacher: i64,
    pub room: Option<i64>,
}

struct Used {
    groups: Vec<u64>,
    teachers: Vec<u64>,
    rooms: Vec<u64>,
    teacher_rooms: Vec<[Option<i64>; WEEK]>,
}

fn bit(slot: usize) -> u64 { 1 << slot }

fn mask(slots: &[usize]) -> u64 {
    slots.iter().fold(0, |result, &slot| result | bit(slot))
}

fn day_mask(mask: u64, slot: usize) -> u64 {
    (mask >> (slot / 8 * 8)) & 255
}

fn valid_day(mut day: u64) -> bool {
    while day.count_ones() > 1 {
        let earlier = day.trailing_zeros();
        day &= day - 1;
        if day.trailing_zeros() - earlier > 2 { return false; }
    }
    true
}

impl Used {
    fn new(data: &Catalog) -> Self {
        Self { groups: vec![0; data.groups.len()], teachers: vec![0; data.teachers.len()],
            rooms: vec![0; data.rooms.len()], teacher_rooms: vec![[None; WEEK]; data.teachers.len()] }
    }

    fn mark(&mut self, data: &Catalog, a: Assignment) {
        let occupied = bit(a.slot as usize);
        for &group in &data.lessons[a.lesson as usize].groups { self.groups[group] |= occupied; }
        self.teachers[a.teacher as usize] |= occupied;
        self.teacher_rooms[a.teacher as usize][a.slot as usize] = a.room;
        if let Some(room) = a.room { self.rooms[room as usize] |= occupied; }
    }

    fn remove(&mut self, data: &Catalog, a: Assignment) {
        let free = !bit(a.slot as usize);
        for &group in &data.lessons[a.lesson as usize].groups { self.groups[group] &= free; }
        self.teachers[a.teacher as usize] &= free;
        self.teacher_rooms[a.teacher as usize][a.slot as usize] = None;
        if let Some(room) = a.room { self.rooms[room as usize] &= free; }
    }

    fn keeps_day_connected(&self, lesson: &Lesson, a: Assignment) -> bool {
        let slot = a.slot as usize;
        valid_day(day_mask(self.teachers[a.teacher as usize], slot))
            && lesson.groups.iter().all(|&group| valid_day(day_mask(self.groups[group], slot)))
    }
}

impl Catalog {
    pub fn valid(&self) -> bool {
        let valid_slots = |slots: &[usize]| slots.iter().all(|slot| *slot < WEEK);
        let valid_building = |building| matches!(building, None | Some(1 | 2));
        !self.groups.is_empty() && self.groups.len() <= 500 && self.lessons.len() <= 12000
            && self.rooms.len() <= 500 && self.teachers.len() <= 1000
            && self.groups.iter().all(|group| !group.code.trim().is_empty() && (1..=10000).contains(&group.students)
                && valid_building(group.building))
            && self.rooms.iter().all(|room| valid_slots(&room.slots)
                && valid_building(room.building)
                && room.preferred.iter().flatten().all(|group| *group < self.groups.len()))
            && self.teachers.iter().all(|teacher| valid_slots(&teacher.slots)
                && teacher.building_slots.iter().all(|slots| valid_slots(slots)))
            && self.lessons.iter().all(|lesson| !lesson.subject.trim().is_empty() && !lesson.groups.is_empty()
                && lesson.groups.iter().all(|group| *group < self.groups.len())
                && lesson.teachers.iter().all(|teacher| *teacher < self.teachers.len())
                && valid_slots(&lesson.slots))
    }

    fn room_fits(&self, lesson: &Lesson, room: &Room) -> bool {
        let students = lesson.groups.iter().map(|&g| self.groups[g].students).sum::<usize>();
        room.capacity >= students && room.kind >= lesson.kind
            && (lesson.minimum_computers == 0 || room.computer_seats.unwrap_or(0) >= lesson.minimum_computers)
    }

    fn building_costs(&self, lesson: &Lesson, teacher: usize, slot: usize) -> [i32; 2] {
        std::array::from_fn(|index| {
            let group_cost = lesson.groups.iter().filter(|&&id| {
                self.groups[id].building.is_some_and(|building| usize::from(building) != index + 1)
            }).count() as i32 * 18;
            let teacher_cost = if self.teachers[teacher].building_slots[1 - index].contains(&slot) { 24 } else { 0 };
            group_cost + teacher_cost
        })
    }

    fn verify(&self, used: &Used, a: Assignment, confirm_teacher: bool) -> Result<(), &'static str> {
        let lesson = self.lessons.get(a.lesson as usize).ok_or("college_lesson")?;
        let slot = a.slot as usize;
        if !lesson.slots.contains(&slot) { return Err("college_slot"); }
        if !(lesson.teachers.contains(&(a.teacher as usize)) || (lesson.teachers.is_empty() && confirm_teacher)) {
            return Err("college_teacher");
        }
        let teacher = self.teachers.get(a.teacher as usize).ok_or("college_teacher")?;
        if !teacher.slots.contains(&slot) { return Err("college_teacher_unavailable"); }
        if used.teachers[a.teacher as usize] & bit(slot) != 0 { return Err("college_teacher_busy"); }
        if lesson.groups.iter().any(|&group| used.groups[group] & bit(slot) != 0) { return Err("college_group_busy"); }
        match (lesson.online, a.room) {
            (true, None) => {}
            (false, Some(index)) => {
                let room = self.rooms.get(index as usize).ok_or("college_room")?;
                if !self.room_fits(lesson, room) || !room.slots.contains(&slot) { return Err("college_room"); }
                if used.rooms[index as usize] & bit(slot) != 0 { return Err("college_room_busy"); }
            }
            _ => return Err("college_room"),
        }
        Ok(())
    }

    pub fn verify_edit(&self, assignments: &[Assignment], change: Assignment, confirm_teacher: bool) -> Result<(), &'static str> {
        let mut used = Used::new(self);
        let old = assignments.iter().find(|a| a.lesson == change.lesson);
        for &a in assignments.iter().filter(|a| a.lesson != change.lesson) { used.mark(self, a); }
        self.verify(&used, change, confirm_teacher || old.is_some_and(|a| a.teacher == change.teacher))?;
        used.mark(self, change);
        let slot = change.slot as usize;
        let lesson = &self.lessons[change.lesson as usize];
        let valid_groups = |slot| lesson.groups.iter().all(|&g| valid_day(day_mask(used.groups[g], slot)));
        if !valid_groups(slot) || !valid_day(day_mask(used.teachers[change.teacher as usize], slot)) {
            return Err("college_gap");
        }
        if let Some(old) = old {
            let slot = old.slot as usize;
            if !valid_groups(slot) || !valid_day(day_mask(used.teachers[old.teacher as usize], slot)) {
                return Err("college_gap");
            }
        }
        Ok(())
    }

    pub fn why_unplaced(&self, index: usize) -> &'static str {
        let lesson = &self.lessons[index];
        if lesson.teachers.is_empty() { return "college_teacher"; }
        let slots = lesson.teachers.iter().fold(0, |a, &t| a | mask(&self.teachers[t].slots)) & mask(&lesson.slots);
        if slots == 0 { return "college_teacher_unavailable"; }
        if !lesson.online && !self.rooms.iter().any(|r| self.room_fits(lesson, r) && mask(&r.slots) & slots != 0) {
            return "college_room";
        }
        "college_slot_conflict"
    }
}

struct Options {
    teachers: Vec<(usize, u64)>,
    rooms: Vec<(Option<usize>, u64)>,
    weight: u32,
}

fn options(data: &Catalog) -> Vec<Options> {
    let teacher_slots: Vec<_> = data.teachers.iter().map(|t| mask(&t.slots)).collect();
    let room_slots: Vec<_> = data.rooms.iter().map(|r| mask(&r.slots)).collect();
    data.lessons.iter().map(|lesson| {
        let allowed = mask(&lesson.slots);
        let teachers: Vec<_> = lesson.teachers.iter().filter(|&&t| !data.teachers[t].name.contains(" или "))
            .map(|&t| (t, teacher_slots[t] & allowed)).collect();
        let rooms: Vec<_> = if lesson.online { vec![(None, ALL)] } else {
            data.rooms.iter().enumerate().filter(|(_, room)| data.room_fits(lesson, room))
                .map(|(r, _)| (Some(r), room_slots[r])).collect()
        };
        let weight = teachers.iter().map(|&(_, slots)| slots.count_ones()).sum::<u32>()
            + rooms.len() as u32;
        Options { teachers, rooms, weight }
    }).collect()
}

pub fn generate(data: &Catalog) -> Vec<Assignment> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let options = options(data);
    let mut best = Vec::new();
    let mut best_score = (0, usize::MAX);
    let mut noise = 713415883_u64;
    let mut rand = || { noise ^= noise << 13; noise ^= noise >> 7; noise ^= noise << 17; noise as u32 };
    for pass in 0..24 {
        if Instant::now() >= deadline { break; }
        let mut ordered: Vec<_> = options.iter().enumerate().filter(|(_, o)| !o.teachers.is_empty() && !o.rooms.is_empty())
            .map(|(index, option)| (option.weight * 16 + rand() % (16 + pass * 18), index)).collect();
        ordered.sort_unstable();
        let mut used = Used::new(data);
        let mut result = Vec::new();
        let mut remaining = Vec::new();
        for (_, index) in ordered {
            if let Some(a) = place(data, &options[index], &used, index, false, rand()) {
                used.mark(data, a);
                result.push(a);
            } else {
                remaining.push(index);
            }
        }
        loop {
            let before = remaining.len();
            remaining.retain(|&index| {
                if let Some(a) = place(data, &options[index], &used, index, true, rand()) {
                    used.mark(data, a);
                    result.push(a);
                    false
                } else { true }
            });
            if before == remaining.len() || remaining.is_empty() { break; }
        }
        let placed: usize = result.iter().map(|a| data.lessons[a.lesson as usize].groups.len()).sum();
        let reserves = result.iter().filter(|a| a.slot % 8 == 0).count();
        if placed > best_score.0 || (placed == best_score.0 && reserves < best_score.1) {
            best_score = (placed, reserves);
            best = result;
        }
    }
    complete(data, &best, &vec![false; data.lessons.len()])
}

pub fn complete(data: &Catalog, current: &[Assignment], locked: &[bool]) -> Vec<Assignment> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let options = options(data);
    let mut used = Used::new(data);
    let mut board = vec![None; data.lessons.len()];
    let mut by_slot = vec![Vec::new(); WEEK];
    for &a in current {
        used.mark(data, a);
        board[a.lesson as usize] = Some(a);
        by_slot[a.slot as usize].push(a.lesson as usize);
    }
    for &a in current {
        let id = a.lesson as usize;
        if locked[id] || !data.teachers[a.teacher as usize].name.contains(" или ") { continue; }
        used.remove(data, a);
        let lesson = &data.lessons[id];
        let replacement = options[id].teachers.iter().map(|&(teacher, _)| Assignment { teacher: teacher as i64, ..a })
            .find(|&candidate| {
                if data.verify(&used, candidate, false).is_err() { return false; }
                used.mark(data, candidate);
                let good = used.keeps_day_connected(lesson, candidate) && used.keeps_day_connected(lesson, a);
                used.remove(data, candidate);
                good
            }).unwrap_or(a);
        board[id] = Some(replacement);
        used.mark(data, replacement);
    }
    let mut order: Vec<_> = (0..board.len()).filter(|&i| !options[i].teachers.is_empty() && !options[i].rooms.is_empty()).collect();
    order.sort_by_key(|&i| (options[i].weight, i));
    for reserve in [false, true] {
        loop {
            let mut progress = false;
            for &index in &order {
                if Instant::now() >= deadline { break; }
                if board[index].is_some() { continue; }
                if let Some(a) = place(data, &options[index], &used, index, reserve, index as u32 * 531) {
                    used.mark(data, a);
                    board[index] = Some(a);
                    by_slot[a.slot as usize].push(index);
                    progress = true;
                }
            }
            if !progress { break; }
        }
    }

    // Keep every existing lesson. A successful repair inserts one new one and
    // moves at most two non-manual lessons. Roll back the entire trial on failure.
    for max_displaced in [1, 2, 2] {
        for &index in &order {
            if Instant::now() >= deadline { break; }
            if board[index].is_some() { continue; }
            let lesson = &data.lessons[index];
            let mut choices = Vec::new();
            for &(teacher, available) in &options[index].teachers {
                for &(room, room_available) in &options[index].rooms {
                    let mut common = available & room_available;
                    while common != 0 {
                        let slot = common.trailing_zeros() as usize;
                        common &= common - 1;
                        let mut blockers = [0; 2];
                        let mut count = 0;
                        for &other in &by_slot[slot] {
                            let a = board[other].expect("slot index is synchronized");
                            let overlap = a.teacher as usize == teacher || (room.is_some() && a.room == room.map(|id| id as i64))
                                || data.lessons[other].groups.iter().any(|g| lesson.groups.contains(g));
                            if !overlap { continue; }
                            if locked[other] || count == max_displaced { count = max_displaced + 1; break; }
                            blockers[count] = other;
                            count += 1;
                        }
                        if count <= max_displaced {
                            let a = Assignment { lesson: index as i64, slot: slot as i64, teacher: teacher as i64, room: room.map(|id| id as i64) };
                            choices.push((count, slot % 8 == 0, a, blockers));
                        }
                    }
                }
            }
            choices.sort_by_key(|&(count, reserve_slot, _, _)| (count, reserve_slot));
            for (count, _, a, blockers) in choices {
                if Instant::now() >= deadline { break; }
                let old: Vec<_> = blockers[..count].iter().map(|&id| board[id].expect("blocker is placed")).collect();
                for &entry in &old { used.remove(data, entry); }
                used.mark(data, a);
                let mut repair = Repair { data, options: &options, used: &mut used, target: a,
                    old: &old, replacements: Vec::new(), deadline };
                if repair.relocate(0) {
                    let replacements = repair.replacements;
                    for entry in old { by_slot[entry.slot as usize].retain(|&id| id != entry.lesson as usize); }
                    for entry in replacements.into_iter().chain([a]) {
                        board[entry.lesson as usize] = Some(entry);
                        by_slot[entry.slot as usize].push(entry.lesson as usize);
                    }
                    break;
                }
                used.remove(data, a);
                for entry in old { used.mark(data, entry); }
            }
        }
    }
    // At a fixed time, move generated lessons into free classrooms when that
    // brings their groups or teacher closer to the preferred campus.
    for (index, entry) in board.iter_mut().enumerate() {
        let Some(a) = *entry else { continue; };
        let Some(room) = a.room else { continue; };
        if locked[index] { continue; }
        let lesson = &data.lessons[index];
        let slot = a.slot as usize;
        let costs = data.building_costs(lesson, a.teacher as usize, slot);
        let cost = |building: Option<u8>| building.map_or(0, |id| costs[usize::from(id) - 1]);
        let current_cost = cost(data.rooms[room as usize].building);
        let replacement = options[index].rooms.iter().filter_map(|&(id, available)| {
            let id = id?;
            let building = data.rooms[id].building?;
            let new_cost = cost(Some(building));
            (new_cost < current_cost && available & !used.rooms[id] & bit(slot) != 0)
                .then_some((new_cost, data.rooms[id].kind, id))
        }).min();
        if let Some((_, _, id)) = replacement {
            used.remove(data, a);
            let moved = Assignment { room: Some(id as i64), ..a };
            used.mark(data, moved);
            *entry = Some(moved);
        }
    }
    board.into_iter().flatten().collect()
}

struct Repair<'a> {
    data: &'a Catalog,
    options: &'a [Options],
    used: &'a mut Used,
    target: Assignment,
    old: &'a [Assignment],
    replacements: Vec<Assignment>,
    deadline: Instant,
}

impl Repair<'_> {
    fn relocate(&mut self, step: usize) -> bool {
        let Some(old) = self.old.get(step) else {
            return self.old.iter().chain(&self.replacements).chain([&self.target])
                .all(|&entry| self.used.keeps_day_connected(&self.data.lessons[entry.lesson as usize], entry));
        };
        let id = old.lesson as usize;
        let noise = (id * 197 + self.target.slot as usize * 157) as u32;
        let mut rejected = Vec::new();
        while rejected.len() < 5 && Instant::now() < self.deadline {
            let replacement = place_excluding(self.data, &self.options[id], self.used, id, true, noise, &rejected);
            let Some(entry) = replacement else { break; };
            self.used.mark(self.data, entry);
            self.replacements.push(entry);
            if self.relocate(step + 1) { return true; }
            self.replacements.pop();
            self.used.remove(self.data, entry);
            rejected.push(entry);
        }
        false
    }
}

fn connected(mask: u64, slot: usize) -> Option<i32> {
    let day = day_mask(mask, slot);
    let cell = bit(slot % 8);
    if day == 0 { return Some(0); }
    if day & ((cell << 1) | (cell >> 1)) != 0 { return Some(-8); }
    if day & ((cell << 2) | (cell >> 2)) != 0 { return Some(-3); }
    None
}

fn place(data: &Catalog, options: &Options, used: &Used, index: usize, reserve: bool, noise: u32) -> Option<Assignment> {
    place_excluding(data, options, used, index, reserve, noise, &[])
}

fn place_excluding(data: &Catalog, options: &Options, used: &Used, index: usize, reserve: bool, noise: u32, rejected: &[Assignment]) -> Option<Assignment> {
    let lesson = &data.lessons[index];
    let group_used = lesson.groups.iter().fold(0, |mask, &group| mask | used.groups[group]);
    let mut best = None;
    let mut best_score = i32::MAX;
    for &(teacher, available) in &options.teachers {
        let mut free = available & !(group_used | used.teachers[teacher]);
        while free != 0 {
            let slot = free.trailing_zeros() as usize;
            free &= free - 1;
            let period = slot % 8;
            if period == 0 && !reserve { continue; }
            let Some(mut score) = connected(used.teachers[teacher], slot) else { continue };
            let mut possible = true;
            for &group in &lesson.groups {
                if let Some(s) = connected(used.groups[group], slot) { score += s; }
                else { possible = false; break; }
            }
            if !possible { continue; }
            score += if period == 0 { 70 } else { period as i32 };
            score += ((noise.rotate_left(slot as u32) ^ (teacher as u32 * 531)) % 15) as i32;
            let building_costs = data.building_costs(lesson, teacher, slot);
            for &(room, room_available) in &options.rooms {
                if room_available & bit(slot) == 0 { continue; }
                let mut room_score = score;
                if let Some(room) = room {
                    if used.rooms[room] & bit(slot) != 0 { continue; }
                    let descriptor = &data.rooms[room];
                    if let Some(building) = descriptor.building {
                        room_score += building_costs[usize::from(building) - 1];
                    }
                    room_score += (descriptor.kind as i32 - lesson.kind as i32) * 9;
                    if descriptor.preferred[usize::from(period >= 4)].is_some_and(|group| lesson.groups.contains(&group)) {
                        room_score -= 9;
                    }
                    let previous_room = (period > 0).then(|| used.teacher_rooms[teacher][slot - 1]).flatten();
                    let next_room = (period < 7).then(|| used.teacher_rooms[teacher][slot + 1]).flatten();
                    if [previous_room, next_room].contains(&Some(room as i64)) { room_score -= 6; }
                }
                if room_score < best_score {
                    let candidate = Assignment { lesson: index as i64, slot: slot as i64,
                        teacher: teacher as i64, room: room.map(|r| r as i64) };
                    if rejected.contains(&candidate) { continue; }
                    best_score = room_score;
                    best = Some(candidate);
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Catalog {
        Catalog {
            version: 2,
            groups: (0..2).map(|id| Group { code: format!("Group {id}"), year: 1, students: 20, building: None }).collect(),
            rooms: vec![],
            teachers: vec![Teacher { name: "Teacher".into(), note: String::new(), slots: (0..WEEK).collect(), building_slots: Default::default() }],
            lessons: vec![online(0, vec![1, 2]), online(1, vec![1])],
            warnings: vec![],
        }
    }

    fn online(group: usize, slots: Vec<usize>) -> Lesson {
        Lesson { subject: "Subject".into(), groups: vec![group], teachers: vec![0], online: true,
            kind: Kind::NoPc, slots, source: String::new(), minimum_computers: 0,
            teacher_source: String::new(), clarification: String::new() }
    }

    fn assigned(lesson: i64, slot: i64) -> Assignment { Assignment { lesson, slot, teacher: 0, room: None } }

    #[test]
    fn moves_a_generated_lesson_but_keeps_manual_positions() {
        let data = setup();
        assert!(complete(&data, &[assigned(0, 1)], &[false; 2]) == [assigned(0, 2), assigned(1, 1)]);
        assert!(complete(&data, &[assigned(0, 1)], &[true, false]) == [assigned(0, 1)]);
    }

    #[test]
    fn rolls_back_a_repair_that_would_open_a_two_period_gap() {
        let mut data = setup();
        data.lessons = vec![online(0, vec![3, 0]), online(1, vec![3]), online(0, vec![1]), online(0, vec![5])];
        let previous = [assigned(0, 3), assigned(2, 1), assigned(3, 5)];
        assert!(complete(&data, &previous, &[false, false, true, true]) == previous);
    }

    #[test]
    fn uses_a_free_room_in_the_groups_campus_without_moving_a_manual_assignment() {
        let mut data = setup();
        data.groups[0].building = Some(1);
        data.rooms = [1, 2].into_iter().map(|building| Room {
            name: format!("Room in building {building}"), capacity: 20, kind: Kind::NoPc,
            computer_seats: Some(0), slots: vec![1], preferred: [None, None], building: Some(building),
        }).collect();
        data.lessons.truncate(1);
        data.lessons[0].online = false;
        let previous = Assignment { room: Some(1), ..assigned(0, 1) };
        let preferred = Assignment { room: Some(0), ..previous };
        assert!(complete(&data, &[previous], &[false]) == [preferred]);
        assert!(complete(&data, &[previous], &[true]) == [previous]);
        data.rooms[0].slots.clear();
        assert!(complete(&data, &[previous], &[false]) == [previous]);
    }
}
