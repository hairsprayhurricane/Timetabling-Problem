use serde::Serialize;
use std::collections::BTreeMap;

pub const DAYS: usize = 7;
pub const PERIODS: usize = 7;
pub const SLOT_COUNT: usize = DAYS * PERIODS;
pub type SlotMask = u64;
pub const ALL_SLOTS: SlotMask = (1 << SLOT_COUNT) - 1;
const SEARCH_NODES: usize = 256;

pub fn bit(slot: usize) -> SlotMask {
    1 << slot
}

pub fn slot_index(weekday: i64, period: i64) -> usize {
    (weekday as usize - 1) * PERIODS + period as usize - 1
}

pub struct Room {
    pub id: i64,
    pub capacity: Option<i64>,
    pub computer_seats: Option<i64>,
    pub available: SlotMask,
}

pub struct Workload {
    pub subject_id: i64,
    pub teacher_id: i64,
    pub pairs: usize,
    pub in_person: bool,
    pub computers: i64,
    pub teacher_available: SlotMask,
    pub allowed: SlotMask,
    pub avoid_consecutive: bool,
}

pub struct Problem {
    pub students: i64,
    pub enabled: SlotMask,
    pub rooms: Vec<Room>,
    pub workload: Vec<Workload>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NoProjectSlots,
    TeacherUnavailable,
    LessonRestricted,
    NoRoomCapacity,
    NoRoomComputers,
    RoomUnavailable,
    NotEnoughSlots,
    CompetingSlots,
}

impl Reason {
    pub fn code(self) -> &'static str {
        match self {
            Self::NoProjectSlots => "no_project_slots",
            Self::TeacherUnavailable => "teacher_unavailable",
            Self::LessonRestricted => "lesson_restricted",
            Self::NoRoomCapacity => "no_room_capacity",
            Self::NoRoomComputers => "no_room_computers",
            Self::RoomUnavailable => "room_unavailable",
            Self::NotEnoughSlots => "not_enough_slots",
            Self::CompetingSlots => "competing_slots",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lesson {
    pub workload: usize,
    pub room_id: Option<i64>,
}

pub struct Unplaced {
    pub workload: usize,
    pub count: usize,
    pub reason: Reason,
}

pub struct Result {
    pub lessons: [Option<Lesson>; SLOT_COUNT],
    pub unplaced: Vec<Unplaced>,
    pub search_limited: bool,
}

#[derive(Clone, Copy)]
struct Choice {
    room_id: Option<i64>,
}

type Assignments = [Option<usize>; SLOT_COUNT];

impl Problem {
    fn room_fits(&self, room: &Room, work: &Workload) -> bool {
        room.capacity.is_some_and(|capacity| capacity >= self.students)
            && (work.computers == 0
                || room.computer_seats.is_some_and(|seats| seats >= work.computers))
    }

    fn choices(&self, work: &Workload) -> ([Option<Choice>; SLOT_COUNT], Reason) {
        let mut choices = [None; SLOT_COUNT];
        let teacher_slots = self.enabled & work.teacher_available;
        let eligible_slots = teacher_slots & work.allowed;
        if self.enabled == 0 {
            return (choices, Reason::NoProjectSlots);
        }
        if teacher_slots == 0 {
            return (choices, Reason::TeacherUnavailable);
        }
        if eligible_slots == 0 {
            return (choices, Reason::LessonRestricted);
        }

        if work.in_person {
            let mut rooms: Vec<_> = self.rooms.iter().filter(|room| self.room_fits(room, work)).collect();
            if rooms.is_empty() {
                let adequate_capacity = self.rooms.iter().any(|room| {
                    room.capacity.is_some_and(|capacity| capacity >= self.students)
                });
                let reason = if adequate_capacity { Reason::NoRoomComputers } else { Reason::NoRoomCapacity };
                return (choices, reason);
            }
            rooms.sort_by_key(|room| {
                let computer_preference = if work.computers > 0 {
                    room.computer_seats.unwrap_or(0)
                } else {
                    room.computer_seats.unwrap_or(i64::MAX)
                };
                (computer_preference, room.capacity, room.id)
            });
            for (slot, choice) in choices.iter_mut().enumerate() {
                if eligible_slots & bit(slot) != 0 {
                    *choice = rooms.iter()
                        .find(|room| room.available & bit(slot) != 0)
                        .map(|room| Choice { room_id: Some(room.id) });
                }
            }
            if choices.iter().all(Option::is_none) {
                return (choices, Reason::RoomUnavailable);
            }
        } else {
            for (slot, choice) in choices.iter_mut().enumerate() {
                if eligible_slots & bit(slot) != 0 {
                    *choice = Some(Choice { room_id: None });
                }
            }
        }

        let count = choices.iter().flatten().count();
        let reason = if count < work.pairs { Reason::NotEnoughSlots } else { Reason::CompetingSlots };
        (choices, reason)
    }

    /// Validate a proposed placement against a timetable with the source slot already removed.
    pub fn can_place(&self, lessons: &[Option<Lesson>; SLOT_COUNT], slot: usize, lesson: Lesson) -> bool {
        let Some(work) = self.workload.get(lesson.workload) else { return false; };
        if slot >= SLOT_COUNT || lessons[slot].is_some()
            || (self.enabled & work.teacher_available & work.allowed & bit(slot)) == 0
        {
            return false;
        }
        if work.in_person {
            if !self.rooms.iter().any(|room| {
                Some(room.id) == lesson.room_id && self.room_fits(room, work)
                    && room.available & bit(slot) != 0
            }) {
                return false;
            }
        } else if lesson.room_id.is_some() {
            return false;
        }
        let is_conflict = |neighbor: usize| {
            conflict(Some(lesson.workload), lessons[neighbor].map(|other| other.workload), &self.workload).is_some()
        };
        if (slot % PERIODS != 0 && is_conflict(slot - 1))
            || (slot % PERIODS != PERIODS - 1 && is_conflict(slot + 1))
        {
            return false;
        }
        lessons.iter().flatten().filter(|other| other.workload == lesson.workload).count() < work.pairs
    }
}

pub fn solve(problem: &Problem) -> Result {
    let (choices, reasons): (Vec<_>, Vec<_>) = problem.workload.iter().map(|work| problem.choices(work)).unzip();
    let by_slot = slot_choices(&choices);
    let demand: Vec<_> = problem.workload.iter().map(|work| work.pairs).collect();
    let upper_bound = demand.iter().fold(0usize, |total, pairs| (total + pairs.min(&SLOT_COUNT)).min(SLOT_COUNT));

    let mut best = [None; SLOT_COUNT];
    let mut best_count = 0;
    let mut pending = vec![BTreeMap::new()];
    let mut steps = 0;
    while let Some(banned) = pending.pop() {
        let assignment = match_slots(&by_slot, &problem.workload, &demand, &banned);
        if assignment.iter().flatten().count() > best_count {
            let (valid, conflict) = remove_adjacent_conflicts(assignment, &problem.workload);
            let count = valid.iter().flatten().count();
            if count > best_count {
                best = valid;
                best_count = count;
            }
            if let Some((subject, left, right)) = conflict
                && assignment.iter().flatten().count() > best_count
            {
                // Every valid solution omits this subject from at least one of the two periods.
                let mut other = banned.clone();
                *other.entry(subject).or_default() |= bit(left);
                pending.push(other);
                let mut banned = banned;
                *banned.entry(subject).or_default() |= bit(right);
                pending.push(banned);
            }
        }
        steps += 1;
        if best_count == upper_bound || steps == SEARCH_NODES {
            break;
        }
    }
    let search_limited = best_count < upper_bound && !pending.is_empty();
    improve(&mut best, &choices, &problem.workload);

    let mut lessons = [None; SLOT_COUNT];
    let mut placed = vec![0; demand.len()];
    for (slot, work) in best.into_iter().enumerate() {
        if let Some(workload) = work {
            let lesson = Lesson { workload, room_id: choices[workload][slot].unwrap().room_id };
            assert!(problem.can_place(&lessons, slot, lesson), "invalid solver assignment");
            lessons[slot] = Some(lesson);
            placed[workload] += 1;
        }
    }
    let unplaced = demand.iter().enumerate()
        .filter(|(workload, pairs)| **pairs > placed[*workload])
        .map(|(workload, pairs)| Unplaced { workload, count: pairs - placed[workload], reason: reasons[workload] })
        .collect();
    Result { lessons, unplaced, search_limited }
}

fn slot_choices(choices: &[[Option<Choice>; SLOT_COUNT]]) -> [Vec<usize>; SLOT_COUNT] {
    let mut by_slot: [Vec<usize>; SLOT_COUNT] = std::array::from_fn(|_| Vec::new());
    let mut workload_order: Vec<_> = (0..choices.len()).collect();
    workload_order.sort_by_key(|&work| choices[work].iter().flatten().count());
    for work in workload_order {
        for (slot, choice) in choices[work].iter().enumerate() {
            if choice.is_some() {
                by_slot[slot].push(work);
            }
        }
    }
    by_slot
}

fn match_slots(
    by_slot: &[Vec<usize>; SLOT_COUNT],
    workload: &[Workload],
    demand: &[usize],
    banned: &BTreeMap<i64, SlotMask>,
) -> Assignments {
    let mut matcher = Matcher {
        by_slot, workload, demand, banned,
        assignments: [None; SLOT_COUNT],
        filled: vec![0; workload.len()],
        seen: vec![false; workload.len()],
    };
    for period in 0..PERIODS {
        for weekday in 0..DAYS {
            matcher.seen.fill(false);
            matcher.augment(weekday * PERIODS + period);
        }
    }
    matcher.assignments
}

struct Matcher<'a> {
    by_slot: &'a [Vec<usize>; SLOT_COUNT],
    workload: &'a [Workload],
    demand: &'a [usize],
    banned: &'a BTreeMap<i64, SlotMask>,
    assignments: Assignments,
    filled: Vec<usize>,
    seen: Vec<bool>,
}

impl Matcher<'_> {
    fn augment(&mut self, slot: usize) -> bool {
        for &work in &self.by_slot[slot] {
            if self.seen[work]
                || self.banned.get(&self.workload[work].subject_id).is_some_and(|mask| mask & bit(slot) != 0)
            {
                continue;
            }
            self.seen[work] = true;
            if self.filled[work] < self.demand[work] {
                self.assignments[slot] = Some(work);
                self.filled[work] += 1;
                return true;
            }
            for other in 0..SLOT_COUNT {
                if self.assignments[other] == Some(work) && self.augment(other) {
                    self.assignments[slot] = Some(work);
                    return true;
                }
            }
        }
        false
    }
}

fn conflict(a: Option<usize>, b: Option<usize>, workload: &[Workload]) -> Option<i64> {
    let (a, b) = (&workload[a?], &workload[b?]);
    (a.subject_id == b.subject_id && (a.avoid_consecutive || b.avoid_consecutive)).then_some(a.subject_id)
}

fn remove_adjacent_conflicts(
    mut assignments: Assignments,
    workload: &[Workload],
) -> (Assignments, Option<(i64, usize, usize)>) {
    let mut first = None;
    for right in 1..SLOT_COUNT {
        if right % PERIODS != 0
            && let Some(subject) = conflict(assignments[right - 1], assignments[right], workload)
        {
            assignments[right] = None;
            first.get_or_insert((subject, right - 1, right));
        }
    }
    (assignments, first)
}

fn adjacent_conflict(assignments: &Assignments, slot: usize, workload: &[Workload]) -> bool {
    (slot % PERIODS > 0 && conflict(assignments[slot - 1], assignments[slot], workload).is_some())
        || (slot % PERIODS < PERIODS - 1 && conflict(assignments[slot], assignments[slot + 1], workload).is_some())
}

fn improve(assignments: &mut Assignments, choices: &[[Option<Choice>; SLOT_COUNT]], workload: &[Workload]) {
    let mut best = score(assignments, workload);
    for _ in 0..12 {
        let mut change = None;
        for left in 0..SLOT_COUNT {
            for right in left + 1..SLOT_COUNT {
                let (a, b) = (assignments[left], assignments[right]);
                if a == b || a.is_some_and(|work| choices[work][right].is_none())
                    || b.is_some_and(|work| choices[work][left].is_none())
                {
                    continue;
                }
                assignments.swap(left, right);
                if !adjacent_conflict(assignments, left, workload)
                    && !adjacent_conflict(assignments, right, workload)
                {
                    let value = score(assignments, workload);
                    if value < best {
                        best = value;
                        change = Some((left, right));
                    }
                }
                assignments.swap(left, right);
            }
        }
        let Some((left, right)) = change else { break; };
        assignments.swap(left, right);
    }
}

fn score(assignments: &Assignments, workload: &[Workload]) -> u32 {
    let mut score = 0;
    for day in assignments.chunks_exact(PERIODS) {
        let mut mask = 0u8;
        let mut chain = 0;
        let mut teachers = [(0, 0u8); PERIODS];
        let mut teacher_count = 0;
        for (period, work) in day.iter().enumerate() {
            if let Some(work) = work {
                mask |= 1 << period;
                chain += 1;
                if chain > 3 {
                    score += 4;
                }
                let teacher = workload[*work].teacher_id;
                if let Some((_, slots)) = teachers[..teacher_count].iter_mut().find(|row| row.0 == teacher) {
                    *slots |= 1 << period;
                } else {
                    teachers[teacher_count] = (teacher, 1 << period);
                    teacher_count += 1;
                }
            } else {
                chain = 0;
            }
        }
        score += 4 * mask.count_ones().pow(2) + 3 * gaps(mask);
        score += teachers[..teacher_count].iter().map(|row| gaps(row.1)).sum::<u32>();
    }
    score
}

fn gaps(mask: u8) -> u32 {
    if mask == 0 { 0 } else { 8 - mask.leading_zeros() - mask.trailing_zeros() - mask.count_ones() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(id: i64, pairs: usize) -> Workload {
        Workload {
            subject_id: id, teacher_id: 1, pairs, in_person: false, computers: 0,
            teacher_available: ALL_SLOTS, allowed: ALL_SLOTS, avoid_consecutive: false,
        }
    }

    fn room(id: i64) -> Room {
        Room { id, capacity: Some(24), computer_seats: Some(24), available: ALL_SLOTS }
    }

    fn problem(enabled: SlotMask, workload: Vec<Workload>) -> Problem {
        Problem { students: 24, enabled, rooms: vec![room(1)], workload }
    }

    #[test]
    fn matching_reassigns_a_flexible_lesson_to_place_both() {
        let mut constrained = work(2, 1);
        constrained.allowed = bit(0);
        let plan = problem(bit(0) | bit(1), vec![work(1, 1), constrained]);
        let result = solve(&plan);
        assert!(result.unplaced.is_empty());
        assert_eq!(result.lessons[0], Some(Lesson { workload: 1, room_id: None }));
        assert_eq!(result.lessons[1], Some(Lesson { workload: 0, room_id: None }));
    }

    #[test]
    fn teacher_and_room_cannot_be_double_booked_in_the_groups_slot() {
        let mut first = work(1, 1);
        first.in_person = true;
        let mut second = work(2, 1);
        second.in_person = true;
        let mut plan = problem(bit(1), vec![first, second]);
        let result = solve(&plan);
        assert_eq!(result.lessons.iter().flatten().count(), 1);
        assert_eq!(result.unplaced[0].reason, Reason::CompetingSlots);
        plan.workload[1].teacher_id = 2;
        let result = solve(&plan);
        assert_eq!(result.lessons.iter().flatten().count(), 1);
        assert_eq!(result.unplaced[0].count, 1);
    }

    #[test]
    fn searches_for_nonconsecutive_placements_across_workload_entries() {
        let mut first = work(1, 1);
        first.avoid_consecutive = true;
        first.allowed = bit(0);
        let mut second = work(1, 1);
        second.avoid_consecutive = true;
        second.allowed = bit(1) | bit(2);
        let result = solve(&problem(bit(0) | bit(1) | bit(2), vec![first, second]));
        assert!(result.unplaced.is_empty());
        assert!(result.lessons[0].is_some());
        assert!(result.lessons[1].is_none());
        assert!(result.lessons[2].is_some());
    }

    #[test]
    fn adjacent_only_slots_return_a_partial_result() {
        let mut work = work(1, 2);
        work.avoid_consecutive = true;
        let result = solve(&problem(bit(0) | bit(1), vec![work]));
        assert_eq!(result.lessons.iter().flatten().count(), 1);
        assert_eq!(result.unplaced[0].count, 1);
        assert!(!result.search_limited);
    }

    #[test]
    fn treats_disabled_days_periods_and_unconfirmed_teacher_slots_as_unavailable() {
        let mut absent = work(1, 1);
        absent.teacher_available = bit(2) | bit(7);
        let mut restricted = work(2, 1);
        restricted.allowed = bit(2);
        let result = solve(&problem(bit(0), vec![absent, restricted, work(3, 2)]));
        assert_eq!(result.lessons.iter().flatten().count(), 1);
        assert_eq!(result.unplaced[0].reason, Reason::TeacherUnavailable);
        assert_eq!(result.unplaced[1].reason, Reason::LessonRestricted);
        assert_eq!(result.unplaced[2].reason, Reason::NotEnoughSlots);
        let result = solve(&problem(0, vec![work(1, 1)]));
        assert_eq!(result.unplaced[0].reason, Reason::NoProjectSlots);
    }

    #[test]
    fn rooms_require_confirmed_capacity_and_computers_where_needed() {
        let mut computer_work = work(1, 1);
        computer_work.in_person = true;
        computer_work.computers = 24;
        let mut plan = problem(bit(0), vec![computer_work]);
        for capacity in [None, Some(23)] {
            plan.rooms[0].capacity = capacity;
            assert_eq!(solve(&plan).unplaced[0].reason, Reason::NoRoomCapacity);
        }
        plan.rooms[0].capacity = Some(24);
        for seats in [None, Some(0), Some(20)] {
            plan.rooms[0].computer_seats = seats;
            assert_eq!(solve(&plan).unplaced[0].reason, Reason::NoRoomComputers);
        }
        plan.rooms[0].computer_seats = None;
        plan.workload[0].computers = 0;
        assert_eq!(solve(&plan).lessons[0].unwrap().room_id, Some(1));
    }

    #[test]
    fn picks_another_slot_and_room_but_online_needs_no_room() {
        let mut on_site = work(1, 1);
        on_site.in_person = true;
        let mut plan = problem(bit(0) | bit(1), vec![on_site, work(2, 1)]);
        plan.rooms[0].available = 0;
        let mut other = room(2);
        other.available = bit(1);
        plan.rooms.push(other);
        let result = solve(&plan);
        assert_eq!(result.lessons[0], Some(Lesson { workload: 1, room_id: None }));
        assert_eq!(result.lessons[1], Some(Lesson { workload: 0, room_id: Some(2) }));
        plan.rooms[1].available = 0;
        assert_eq!(solve(&plan).unplaced[0].reason, Reason::RoomUnavailable);
        plan.rooms.clear();
        let result = solve(&plan);
        assert_eq!(result.unplaced[0].reason, Reason::NoRoomCapacity);
        assert_eq!(result.lessons.iter().flatten().count(), 1);
    }

    #[test]
    fn manual_placement_rechecks_slot_teacher_room_and_adjacent_lesson() {
        let mut on_site = work(1, 2);
        on_site.in_person = true;
        on_site.computers = 24;
        on_site.avoid_consecutive = true;
        on_site.teacher_available &= !bit(4);
        let mut plan = problem(bit(0) | bit(1) | bit(2) | bit(4) | bit(5), vec![on_site]);
        plan.rooms[0].available = bit(0) | bit(1) | bit(2) | bit(4);
        let lesson = Lesson { workload: 0, room_id: Some(1) };
        let mut saved = [None; SLOT_COUNT];
        saved[0] = Some(lesson);
        for slot in [0, 1, 3, 4, 5, 49] {
            assert!(!plan.can_place(&saved, slot, lesson));
        }
        assert!(plan.can_place(&saved, 2, lesson));
        assert!(!plan.can_place(&saved, 2, Lesson { workload: 0, room_id: None }));
        plan.rooms[0].computer_seats = Some(23);
        assert!(!plan.can_place(&saved, 2, lesson));
    }
}
