use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use rand::seq::SliceRandom;
use serde::Serialize;

use crate::poker::card::{Card, full_deck};
use crate::poker::eval::{HandScore, best_hand, starting_hand};
use crate::protocol::{Action, ActionsView, Award, ChatMessage, Look, SeatView, TableSummary, TableView};

pub const ACTION_TIMEOUT: Duration = Duration::from_secs(30);
pub const NEXT_HAND_DELAY: Duration = Duration::from_secs(5);
pub const BOT_THINK: Duration = Duration::from_millis(1200);
const BOT_NAMES: [&str; 6] = ["Ace", "Bluff", "Chip", "Dealer", "Lucky", "River"];
const LOG_CAP: usize = 80;
/// How long a dropped player has to reconnect (a page reload, a network
/// blip) before they count as away.
pub const AWAY_GRACE: Duration = Duration::from_secs(10);
/// A player away this long gives up their seat. Coupled with
/// `lobby::SEATED_IDLE_TIMEOUT`; see the note there before changing either.
pub const AWAY_SEAT_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// A connected player who lets the timer run out this many turns in a row
/// sits out until they sit back in, so an idle tab doesn't stall every hand.
pub const IDLE_TIMEOUTS: u8 = 2;
const CHAT_CAP: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Waiting,
    Preflop,
    Flop,
    Turn,
    River,
    Showdown,
}

impl Stage {
    fn is_betting(self) -> bool {
        matches!(self, Stage::Preflop | Stage::Flop | Stage::Turn | Stage::River)
    }
}

#[derive(Clone, Debug)]
pub struct Seat {
    pub player_id: String,
    pub name: String,
    pub look: Look,
    pub stack: u64,
    /// Chips committed on the current street.
    pub bet: u64,
    /// Chips committed in the whole hand, used for side pots.
    pub invested: u64,
    pub hole: Vec<Card>,
    pub in_hand: bool,
    pub folded: bool,
    pub all_in: bool,
    pub acted: bool,
    /// Stood up mid-hand; removed once the hand ends.
    pub leaving: bool,
    /// When a human's last connection closed, if it hasn't reopened. After
    /// `AWAY_GRACE` they sit out of new hands, so their stack keeps until they
    /// reconnect, the table closes, or `AWAY_SEAT_TIMEOUT` frees the seat.
    pub away_since: Option<Instant>,
    /// Consecutive turns the timer ran out on. Reset by any action they take.
    pub timeouts: u8,
    /// When they started sitting out after `IDLE_TIMEOUTS` timeouts. Like an
    /// away player they keep their stack but aren't dealt in, until they sit
    /// back in or `AWAY_SEAT_TIMEOUT` frees the seat. Reconnecting doesn't
    /// count: the client reconnects on its own.
    pub sitting_out_since: Option<Instant>,
}

impl Seat {
    fn new(player_id: &str, name: &str, look: Look, stack: u64) -> Self {
        Self {
            player_id: player_id.to_string(),
            name: name.to_string(),
            look,
            stack,
            bet: 0,
            invested: 0,
            hole: Vec::new(),
            in_hand: false,
            folded: false,
            all_in: false,
            acted: false,
            leaving: false,
            away_since: None,
            timeouts: 0,
            sitting_out_since: None,
        }
    }

    fn live(&self) -> bool {
        self.in_hand && !self.folded
    }

    /// Can be dealt into the next hand.
    fn dealable(&self, now: Instant) -> bool {
        self.stack > 0 && !self.leaving && !self.is_absent(now)
    }

    /// Away, or sitting out after idling: either way nobody will act for them.
    fn is_absent(&self, now: Instant) -> bool {
        self.is_away(now) || self.sitting_out_since.is_some()
    }

    /// Away or sitting out for long enough to lose the seat.
    fn absent_too_long(&self, now: Instant) -> bool {
        [self.away_since, self.sitting_out_since]
            .into_iter()
            .flatten()
            .any(|since| now.duration_since(since) >= AWAY_SEAT_TIMEOUT)
    }

    /// Disconnected for longer than the grace period.
    fn is_away(&self, now: Instant) -> bool {
        self.away_since
            .is_some_and(|since| now.duration_since(since) >= AWAY_GRACE)
    }

    fn can_act(&self) -> bool {
        self.in_hand && !self.folded && !self.all_in
    }
}

pub struct TableConfig {
    pub name: String,
    pub small_blind: u64,
    pub big_blind: u64,
    pub buy_in: u64,
    pub max_seats: usize,
    pub private: bool,
}

struct Pot {
    amount: u64,
    eligible: Vec<usize>,
}

pub struct Table {
    pub code: String,
    pub config: TableConfig,
    pub seats: Vec<Option<Seat>>,
    pub button: Option<usize>,
    pub stage: Stage,
    pub board: Vec<Card>,
    deck: Vec<Card>,
    pub current_bet: u64,
    pub min_raise: u64,
    pub to_act: Option<usize>,
    /// Seat that acted last; the next action search starts after it.
    action_from: usize,
    pub deadline: Option<Instant>,
    next_hand_at: Option<Instant>,
    bot_due: Option<Instant>,
    pub awards: Vec<Award>,
    pub reveal: bool,
    hand_id: u64,
    log: VecDeque<String>,
    chat: VecDeque<ChatMessage>,
    /// Open connections per player id, seated or not. With none, no new hand
    /// is dealt.
    connections: HashMap<String, usize>,
}

impl Table {
    pub fn new(code: String, config: TableConfig) -> Self {
        let min_raise = config.big_blind;
        let seats = (0..config.max_seats).map(|_| None).collect();
        Self {
            code,
            config,
            seats,
            button: None,
            stage: Stage::Waiting,
            board: Vec::new(),
            deck: Vec::new(),
            current_bet: 0,
            min_raise,
            to_act: None,
            action_from: 0,
            deadline: None,
            next_hand_at: None,
            bot_due: None,
            awards: Vec::new(),
            reveal: false,
            hand_id: 0,
            log: VecDeque::new(),
            chat: VecDeque::new(),
            connections: HashMap::new(),
        }
    }

    pub fn summary(&self) -> TableSummary {
        TableSummary {
            code: self.code.clone(),
            name: self.config.name.clone(),
            small_blind: self.config.small_blind,
            big_blind: self.config.big_blind,
            buy_in: self.config.buy_in,
            max_seats: self.config.max_seats,
            private: self.config.private,
            players: self.seats.iter().flatten().count(),
            stage: self.stage,
        }
    }

    pub fn sit(&mut self, player_id: &str, name: &str, look: Look, seat: usize, now: Instant) -> Result<(), String> {
        if seat >= self.seats.len() {
            return Err("No such seat".into());
        }
        if self.seats[seat].is_some() {
            return Err("That seat is taken".into());
        }
        if self.seat_of(player_id).is_some() {
            return Err("You are already seated at this table".into());
        }
        let mut new_seat = Seat::new(player_id, name, look, self.config.buy_in);
        new_seat.away_since = (!self.connections.contains_key(player_id)).then_some(now);
        self.seats[seat] = Some(new_seat);
        self.push_log(format!("{name} sat down in seat {}", seat + 1));
        self.schedule_next_hand(now);
        Ok(())
    }

    pub fn stand(&mut self, player_id: &str, now: Instant) -> Result<(), String> {
        let idx = self.seat_of(player_id).ok_or("You are not seated")?;
        // Already on the way out (stood mid-hand): the seat goes when the
        // hand ends, so a second `stand` has nothing left to do.
        if self.seat(idx).leaving {
            return Ok(());
        }
        let name = self.seat_name(idx);
        self.leave_seat(idx, &name, now);
        if !self.has_humans() {
            self.clear_bots(now);
        }
        Ok(())
    }

    /// Deals a player who sat out after idling back into the next hand.
    /// Refused otherwise, so it can't be used to reset the timeout count.
    pub fn sit_in(&mut self, player_id: &str, now: Instant) -> Result<(), String> {
        let idx = self.seat_of(player_id).ok_or("You are not seated")?;
        if self.seat(idx).sitting_out_since.is_none() {
            return Err("You are not sitting out".into());
        }
        self.end_sit_out(idx, now);
        Ok(())
    }

    fn end_sit_out(&mut self, idx: usize, now: Instant) {
        let seat = self.seat_mut(idx);
        seat.timeouts = 0;
        if seat.sitting_out_since.take().is_some() {
            let name = self.seat_name(idx);
            self.push_log(format!("{name} is back"));
            self.schedule_next_hand(now);
        }
    }

    /// Seats a bot at the request of `player_id`, who must be a seated human.
    /// Spectators can't change who plays, and requiring a human keeps a
    /// bots-only game from running on its own.
    pub fn add_bot(&mut self, player_id: &str, now: Instant) -> Result<(), String> {
        self.require_seated_human(player_id)?;
        self.seat_bot(now)
    }

    /// Removes every bot at the request of `player_id`, who must be a seated
    /// human, so a spectator can't fold the bots out of a hand.
    pub fn remove_bots(&mut self, player_id: &str, now: Instant) -> Result<(), String> {
        self.require_seated_human(player_id)?;
        self.clear_bots(now);
        Ok(())
    }

    fn require_seated_human(&self, player_id: &str) -> Result<(), String> {
        match self.seat_of(player_id) {
            Some(idx) if !self.is_bot(idx) && !self.seat(idx).leaving => Ok(()),
            _ => Err("Take a seat to manage bots".into()),
        }
    }

    fn seat_bot(&mut self, now: Instant) -> Result<(), String> {
        let seat = self.seats.iter().position(|s| s.is_none()).ok_or("The table is full")?;
        let name = self.free_bot_name();
        use rand::Rng;
        let id = format!("bot:{:x}", rand::rng().random::<u64>());
        let look = random_look();
        self.seats[seat] = Some(Seat::new(&id, &name, look, self.config.buy_in));
        self.push_log(format!("{name} sat down in seat {}", seat + 1));
        self.schedule_next_hand(now);
        Ok(())
    }

    /// The first name in `BOT_NAMES` no seated bot is using, so two seats never
    /// share a name in the log or awards. Past the last name, the list repeats
    /// with a number ("Ace 2").
    fn free_bot_name(&self) -> String {
        let taken: Vec<&str> = self
            .seats
            .iter()
            .flatten()
            .filter(|s| s.player_id.starts_with("bot:"))
            .map(|s| s.name.as_str())
            .collect();
        (1..)
            .flat_map(|round| {
                BOT_NAMES.iter().map(move |n| {
                    if round == 1 {
                        n.to_string()
                    } else {
                        format!("{n} {round}")
                    }
                })
            })
            .find(|name| !taken.contains(&name.as_str()))
            .expect("there are more names than seats")
    }

    fn clear_bots(&mut self, now: Instant) {
        let bots: Vec<usize> = (0..self.seats.len())
            .filter(|&i| self.seats[i].as_ref().is_some_and(|s| s.player_id.starts_with("bot:")))
            .collect();
        for idx in bots {
            if self.seats[idx].is_some() {
                let name = self.seat_name(idx);
                self.leave_seat(idx, &name, now);
            }
        }
    }

    /// Records a new connection for `player_id`. A seated player who was away
    /// is dealt back in.
    pub fn connect(&mut self, player_id: &str, now: Instant) {
        *self.connections.entry(player_id.to_string()).or_default() += 1;
        if let Some(idx) = self.seat_of(player_id) {
            let was_away = self.seat(idx).is_away(now);
            self.seat_mut(idx).away_since = None;
            if was_away && self.seat(idx).sitting_out_since.is_none() {
                let name = self.seat_name(idx);
                self.push_log(format!("{name} is back"));
            }
        }
        self.schedule_next_hand(now);
    }

    /// Records a closed connection. When a seated player's last connection
    /// closes they sit out once `AWAY_GRACE` passes; when the last connection
    /// of all closes, no new hand is dealt.
    pub fn disconnect(&mut self, player_id: &str, now: Instant) {
        let Some(count) = self.connections.get_mut(player_id) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        self.connections.remove(player_id);
        if let Some(idx) = self.seat_of(player_id)
            && !self.seat(idx).leaving
        {
            self.seat_mut(idx).away_since = Some(now);
        }
        self.schedule_next_hand(now);
    }

    /// Whether a human still holds a seat. A seat whose player stood up
    /// mid-hand only stays until the hand ends, so it doesn't count.
    pub fn has_humans(&self) -> bool {
        self.seats
            .iter()
            .flatten()
            .any(|s| !s.leaving && !s.player_id.starts_with("bot:"))
    }

    fn is_bot(&self, idx: usize) -> bool {
        self.seats[idx]
            .as_ref()
            .is_some_and(|s| s.player_id.starts_with("bot:"))
    }

    fn leave_seat(&mut self, idx: usize, name: &str, now: Instant) {
        if self.seat(idx).in_hand {
            self.seat_mut(idx).leaving = true;
            self.push_log(format!("{name} leaves the table"));
            // An all-in seat's chips are already committed and it has nothing
            // left to decide, so it stays in to showdown. Only fold a seat
            // that could still act.
            if self.seat(idx).can_act() {
                self.take_action(idx, Action::Fold, now);
            }
        } else {
            self.seats[idx] = None;
            self.push_log(format!("{name} left the table"));
            self.schedule_next_hand(now);
        }
    }

    pub fn act(&mut self, player_id: &str, action: Action, now: Instant) -> Result<(), String> {
        let idx = self.seat_of(player_id).ok_or("You are not seated at this table")?;
        if self.to_act != Some(idx) {
            return Err("It's not your turn".into());
        }
        // All-in against players who are all in already can only match them.
        let action = match action {
            Action::AllIn if !self.opponent_can_act(idx) => Action::Call,
            action => action,
        };
        self.validate(idx, action)?;
        // Someone who sat out mid-hand and acts when it comes back to them
        // is clearly back.
        self.end_sit_out(idx, now);
        self.take_action(idx, action, now);
        Ok(())
    }

    /// Posts a chat message. A seated sender always chats under their seat
    /// name, so the name a connection gave can't pass for a player's.
    /// Everyone else is marked as a spectator.
    pub fn chat(&mut self, player_id: &str, name: &str, text: &str) {
        let (name, spectator) = match self.seat_of(player_id) {
            Some(idx) => (self.seat_name(idx), false),
            None => (name.to_string(), true),
        };
        // The newest message is never dropped, so ids keep counting past the cap.
        let id = self.chat.back().map_or(0, |last| last.id + 1);
        if self.chat.len() == CHAT_CAP {
            self.chat.pop_front();
        }
        self.chat.push_back(ChatMessage {
            id,
            name,
            text: text.to_string(),
            spectator,
        });
    }

    /// Advances timers. Returns true when the state changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let expired: Vec<String> = self
            .seats
            .iter()
            .flatten()
            .filter(|s| s.absent_too_long(now))
            .map(|s| s.player_id.clone())
            .collect();
        if !expired.is_empty() {
            for player_id in expired {
                let _ = self.stand(&player_id, now);
            }
            return true;
        }
        // An absent player can't act, so check or fold for them instead of
        // holding up the hand for the full timer.
        if let Some(idx) = self.to_act.filter(|&i| self.seat(i).is_absent(now)) {
            let to_call = self.current_bet.saturating_sub(self.seat(idx).bet);
            let action = if to_call == 0 { Action::Check } else { Action::Fold };
            self.take_action(idx, action, now);
            return true;
        }
        if let (Some(idx), Some(due)) = (self.to_act, self.bot_due)
            && now >= due
        {
            self.bot_due = None;
            let action = self.bot_action(idx);
            self.take_action(idx, action, now);
            return true;
        }
        if let (Some(idx), Some(deadline)) = (self.to_act, self.deadline)
            && now >= deadline
        {
            let name = self.seat_name(idx);
            let to_call = self.current_bet.saturating_sub(self.seat(idx).bet);
            self.push_log(format!("{name} ran out of time"));
            let seat = self.seat_mut(idx);
            // A connection that dropped this turn is a network blip, not
            // idling; `AWAY_GRACE` and `AWAY_SEAT_TIMEOUT` handle it.
            if seat.away_since.is_none() {
                seat.timeouts = seat.timeouts.saturating_add(1);
            }
            if seat.timeouts >= IDLE_TIMEOUTS && seat.sitting_out_since.is_none() {
                seat.sitting_out_since = Some(now);
                self.push_log(format!("{name} is sitting out"));
            }
            let action = if to_call == 0 { Action::Check } else { Action::Fold };
            self.take_action(idx, action, now);
            return true;
        }
        if let Some(at) = self.next_hand_at
            && now >= at
        {
            self.start_hand(now);
            return true;
        }
        false
    }

    /// People watching without a seat: distinct connected player ids, so a
    /// second tab doesn't count twice and seated players don't count at all.
    pub fn spectators(&self) -> usize {
        self.connections.keys().filter(|id| self.seat_of(id).is_none()).count()
    }

    pub fn view(&self, viewer: Option<&str>, viewers: usize, now: Instant) -> TableView {
        let you = viewer.and_then(|p| self.seat_of(p));
        let pot: u64 = self.seats.iter().flatten().map(|s| s.invested).sum();

        let seats = self
            .seats
            .iter()
            .enumerate()
            .map(|(i, slot)| {
                slot.as_ref().map(|s| {
                    let show = !s.hole.is_empty() && (Some(i) == you || self.stage == Stage::Showdown);
                    SeatView {
                        seat: i,
                        name: s.name.clone(),
                        look: s.look,
                        is_bot: s.player_id.starts_with("bot:"),
                        stack: s.stack,
                        bet: s.bet,
                        in_hand: s.in_hand,
                        folded: s.folded,
                        all_in: s.all_in,
                        leaving: s.leaving,
                        away: s.is_away(now),
                        sitting_out: s.sitting_out_since.is_some(),
                        is_you: Some(i) == you,
                        is_button: self.button == Some(i),
                        is_turn: self.to_act == Some(i),
                        hole: if show {
                            s.hole.iter().map(|c| c.code()).collect()
                        } else {
                            Vec::new()
                        },
                    }
                })
            })
            .collect();

        let actions = you.filter(|&i| self.to_act == Some(i)).map(|i| {
            let seat = self.seat(i);
            let to_call = self.current_bet.saturating_sub(seat.bet);
            let max_raise_to = seat.bet + seat.stack;
            ActionsView {
                can_check: to_call == 0,
                to_call: to_call.min(seat.stack),
                min_raise_to: (self.current_bet + self.min_raise).min(max_raise_to),
                max_raise_to,
                can_raise: self.can_raise(i),
            }
        });

        TableView {
            code: self.code.clone(),
            name: self.config.name.clone(),
            small_blind: self.config.small_blind,
            big_blind: self.config.big_blind,
            buy_in: self.config.buy_in,
            max_seats: self.config.max_seats,
            private: self.config.private,
            stage: self.stage,
            board: self.board.iter().map(|c| c.code()).collect(),
            pot,
            current_bet: self.current_bet,
            min_raise: self.min_raise,
            button: self.button,
            to_act: self.to_act,
            turn_ms_left: self
                .deadline
                .map(|d| d.saturating_duration_since(now).as_millis() as u64),
            seats,
            you,
            actions,
            hand_id: self.hand_id,
            your_hand: you.and_then(|i| self.hand_description(i)),
            awards: self.awards.clone(),
            reveal: self.reveal,
            log: self.log.iter().cloned().collect(),
            chat: self.chat.iter().cloned().collect(),
            viewers,
        }
    }

    fn hand_description(&self, idx: usize) -> Option<String> {
        let seat = self.seats[idx].as_ref()?;
        if !seat.in_hand || seat.hole.len() != 2 {
            return None;
        }
        if self.board.len() < 3 {
            return Some(starting_hand(seat.hole[0], seat.hole[1]));
        }
        let mut cards = seat.hole.clone();
        cards.extend_from_slice(&self.board);
        Some(best_hand(&cards).describe())
    }

    fn seat(&self, idx: usize) -> &Seat {
        self.seats[idx].as_ref().expect("seat is occupied")
    }

    fn seat_mut(&mut self, idx: usize) -> &mut Seat {
        self.seats[idx].as_mut().expect("seat is occupied")
    }

    fn seat_name(&self, idx: usize) -> String {
        self.seats[idx].as_ref().map(|s| s.name.clone()).unwrap_or_default()
    }

    fn seat_of(&self, player_id: &str) -> Option<usize> {
        self.seats
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|s| s.player_id == player_id))
    }

    /// First occupied seat after `from` (cyclic) that matches `pred`.
    fn next_seat(&self, from: usize, pred: impl Fn(&Seat) -> bool) -> Option<usize> {
        let n = self.seats.len();
        (1..=n)
            .map(|k| (from + k) % n)
            .find(|&i| self.seats[i].as_ref().is_some_and(&pred))
    }

    fn eligible_count(&self, now: Instant) -> usize {
        self.seats.iter().flatten().filter(|s| s.dealable(now)).count()
    }

    /// Whether a new hand can be dealt: two players can play and someone is
    /// connected to see it.
    /// A hand needs two dealable seats, one of them a human: bots never play
    /// on their own, even while the only human is sitting out or busted.
    fn can_deal(&self, now: Instant) -> bool {
        !self.connections.is_empty()
            && self.eligible_count(now) >= 2
            && self
                .seats
                .iter()
                .flatten()
                .any(|s| s.dealable(now) && !s.player_id.starts_with("bot:"))
    }

    fn push_log(&mut self, msg: String) {
        if self.log.len() == LOG_CAP {
            self.log.pop_front();
        }
        self.log.push_back(msg);
    }

    fn schedule_next_hand(&mut self, now: Instant) {
        if self.stage.is_betting() {
            return;
        }
        // After a showdown the timer runs even when no hand can follow: the
        // result stays up for the delay, then `start_hand` clears the table.
        if self.can_deal(now) || self.stage == Stage::Showdown {
            if self.next_hand_at.is_none() {
                self.next_hand_at = Some(now + NEXT_HAND_DELAY);
            }
        } else {
            self.next_hand_at = None;
        }
    }

    /// Rough hand strength from 0.0 (trash) to 1.0 (monster).
    fn hand_strength(&self, idx: usize) -> f64 {
        let seat = self.seat(idx);
        if self.board.len() < 3 {
            let (a, b) = (seat.hole[0], seat.hole[1]);
            let hi = a.rank.max(b.rank) as f64;
            let lo = a.rank.min(b.rank) as f64;
            if a.rank == b.rank {
                return (0.5 + hi / 28.0).min(0.99);
            }
            let mut s = (hi + lo) / 40.0;
            if a.suit == b.suit {
                s += 0.06;
            }
            if hi - lo <= 2.0 {
                s += 0.05;
            }
            s.min(0.95)
        } else {
            let mut cards = seat.hole.clone();
            cards.extend_from_slice(&self.board);
            let category = best_hand(&cards).category() as f64;
            (0.15 + 0.1 * category).min(0.99)
        }
    }

    /// Simple strength-and-pot-odds policy. The result is always legal.
    fn bot_action(&self, idx: usize) -> Action {
        use rand::Rng;
        let mut rng = rand::rng();
        let seat = self.seat(idx);
        let strength = self.hand_strength(idx);
        let to_call = self.current_bet.saturating_sub(seat.bet);
        let max_to = seat.bet + seat.stack;
        let min_to = self.current_bet + self.min_raise;
        let pot: u64 = self.seats.iter().flatten().map(|s| s.invested).sum();
        let roll: f64 = rng.random();

        let can_raise = self.can_raise(idx);
        let raise = |fraction: f64| -> Action {
            if !can_raise || min_to > max_to {
                return Action::Call;
            }
            let target = (self.current_bet as f64 + (pot + to_call) as f64 * fraction).round() as u64;
            let target = target.clamp(min_to, max_to);
            if target >= max_to {
                Action::AllIn
            } else {
                Action::Raise { amount: target }
            }
        };

        if to_call == 0 {
            if strength > 0.72 && roll < 0.6 {
                raise(0.6)
            } else if strength < 0.3 && roll < 0.08 {
                raise(0.5)
            } else {
                Action::Check
            }
        } else {
            let odds = to_call as f64 / (pot + to_call) as f64;
            if strength > 0.85 && roll < 0.5 {
                raise(1.0)
            } else if strength >= odds + 0.1 || (strength >= odds && roll < 0.5) {
                Action::Call
            } else {
                Action::Fold
            }
        }
    }

    fn validate(&self, idx: usize, action: Action) -> Result<(), String> {
        let seat = self.seat(idx);
        match action {
            Action::Check => {
                let to_call = self.current_bet.saturating_sub(seat.bet);
                if to_call > 0 {
                    return Err(format!("You must call {to_call} or fold"));
                }
                Ok(())
            }
            Action::Raise { .. } | Action::AllIn
                if seat.bet + seat.stack > self.current_bet && !self.can_raise(idx) =>
            {
                if self.opponent_can_act(idx) {
                    Err("Betting isn't reopened: you can only call or fold".into())
                } else {
                    Err("Everyone else is all-in: you can only call or fold".into())
                }
            }
            Action::Raise { amount } => {
                let max_to = seat.bet + seat.stack;
                if amount <= self.current_bet {
                    return Err("A raise must be larger than the current bet".into());
                }
                if amount > max_to {
                    return Err("You don't have that many chips".into());
                }
                let min_to = self.current_bet + self.min_raise;
                if amount < min_to && amount != max_to {
                    return Err(format!("Minimum raise is to {min_to}"));
                }
                Ok(())
            }
            Action::Fold | Action::Call | Action::AllIn => Ok(()),
        }
    }

    fn take_action(&mut self, idx: usize, action: Action, now: Instant) {
        let name = self.seat_name(idx);
        let to_call = self.current_bet.saturating_sub(self.seat(idx).bet);
        match action {
            Action::Fold => {
                self.seat_mut(idx).folded = true;
                self.push_log(format!("{name} folds"));
            }
            Action::Check => self.push_log(format!("{name} checks")),
            Action::Call if to_call == 0 => self.push_log(format!("{name} checks")),
            Action::Call => {
                let pay = to_call.min(self.seat(idx).stack);
                self.commit(idx, pay);
                let suffix = if self.seat(idx).all_in { " (all-in)" } else { "" };
                self.push_log(format!("{name} calls {pay}{suffix}"));
            }
            Action::AllIn => {
                let total = self.seat(idx).bet + self.seat(idx).stack;
                if total > self.current_bet {
                    self.raise_to(idx, total);
                } else {
                    let pay = self.seat(idx).stack;
                    self.commit(idx, pay);
                    self.push_log(format!("{name} calls {pay} (all-in)"));
                }
            }
            Action::Raise { amount } => self.raise_to(idx, amount),
        }

        if self.to_act == Some(idx) {
            self.to_act = None;
            self.deadline = None;
            self.bot_due = None;
            self.action_from = idx;
        }
        self.seat_mut(idx).acted = true;
        self.advance(now);
    }

    fn commit(&mut self, idx: usize, amount: u64) {
        let seat = self.seat_mut(idx);
        let amount = amount.min(seat.stack);
        seat.stack -= amount;
        seat.bet += amount;
        seat.invested += amount;
        if seat.stack == 0 {
            seat.all_in = true;
        }
    }

    fn raise_to(&mut self, idx: usize, to: u64) {
        let name = self.seat_name(idx);
        let prev = self.current_bet;
        let delta = to - self.seat(idx).bet;
        self.commit(idx, delta);

        let size = to - prev;
        self.current_bet = to;

        // Only a full raise reopens the betting. After an incomplete all-in raise,
        // players who already acted may only call or fold (see `can_raise`).
        // An opening bet always reopens it, even a short all-in one: players who
        // checked haven't faced a bet yet. A short bet doesn't lower the raise size.
        let full = size >= self.min_raise;
        if full {
            self.min_raise = size;
        }
        if full || prev == 0 {
            for (i, slot) in self.seats.iter_mut().enumerate() {
                if let Some(seat) = slot
                    && i != idx
                    && seat.can_act()
                {
                    seat.acted = false;
                }
            }
        }

        let verb = if prev == 0 { "bets" } else { "raises to" };
        let suffix = if self.seat(idx).all_in { " (all-in)" } else { "" };
        self.push_log(format!("{name} {verb} {to}{suffix}"));
    }

    /// Whether the seat may raise. A seat that has already acted on this street
    /// can raise again only after the bet has grown by at least a full raise since
    /// then, either from one full raise (which clears `acted`) or from several
    /// incomplete all-in raises that add up to one.
    /// A raise also needs someone left to call it: with every opponent folded
    /// or all-in, the extra would only come back as a pot nobody else can win.
    fn can_raise(&self, idx: usize) -> bool {
        let seat = self.seat(idx);
        let has_chips = seat.bet + seat.stack > self.current_bet;
        has_chips
            && (!seat.acted || self.current_bet.saturating_sub(seat.bet) >= self.min_raise)
            && self.opponent_can_act(idx)
    }

    /// Whether any other seat still has chips to bet with in this hand.
    fn opponent_can_act(&self, idx: usize) -> bool {
        self.seats
            .iter()
            .enumerate()
            .any(|(i, s)| i != idx && s.as_ref().is_some_and(Seat::can_act))
    }

    /// Seat that must act next, or None when the betting round is complete.
    fn next_to_act(&self) -> Option<usize> {
        let cb = self.current_bet;
        let able = self.seats.iter().flatten().filter(|s| s.can_act()).count();
        // With nobody left to bet against, the last seat with chips only acts
        // to match a live bet bigger than its own; the price alone can be more
        // than anyone put in, as with a big blind posted short.
        let top = self
            .seats
            .iter()
            .flatten()
            .filter(|s| s.live())
            .map(|s| s.bet)
            .max()
            .unwrap_or(0);
        self.next_seat(self.action_from, |s| {
            s.can_act() && (!s.acted || s.bet < cb) && !(able <= 1 && s.bet >= top)
        })
    }

    fn advance(&mut self, now: Instant) {
        loop {
            let live = self.seats.iter().flatten().filter(|s| s.live()).count();
            if live <= 1 {
                return self.resolve(now);
            }
            if let Some(idx) = self.next_to_act() {
                if self.to_act != Some(idx) {
                    self.to_act = Some(idx);
                    self.deadline = Some(now + ACTION_TIMEOUT);
                    self.bot_due = self.is_bot(idx).then(|| now + BOT_THINK);
                }
                return;
            }
            if self.stage == Stage::River {
                return self.resolve(now);
            }
            self.next_street();
        }
    }

    fn next_street(&mut self) {
        for seat in self.seats.iter_mut().flatten() {
            seat.bet = 0;
            seat.acted = false;
        }
        self.current_bet = 0;
        self.min_raise = self.config.big_blind;
        self.action_from = self.button.unwrap_or(0);

        let (count, stage, label) = match self.stage {
            Stage::Preflop => (3, Stage::Flop, "Flop"),
            Stage::Flop => (1, Stage::Turn, "Turn"),
            _ => (1, Stage::River, "River"),
        };
        for _ in 0..count {
            if let Some(card) = self.deck.pop() {
                self.board.push(card);
            }
        }
        self.stage = stage;
        let board = self.board.iter().map(|c| c.code()).collect::<Vec<_>>().join(" ");
        self.push_log(format!("{label}: {board}"));
    }

    fn start_hand(&mut self, now: Instant) {
        for seat in self.seats.iter_mut().flatten() {
            seat.hole.clear();
            seat.bet = 0;
            seat.invested = 0;
            seat.folded = false;
            seat.all_in = false;
            seat.acted = false;
            seat.in_hand = seat.dealable(now);
        }
        self.next_hand_at = None;

        let n = self.seats.len();
        let players: Vec<usize> = (0..n)
            .filter(|&i| self.seats[i].as_ref().is_some_and(|s| s.in_hand))
            .collect();
        // A human can go away between scheduling and dealing, and a showdown
        // schedules this even when no hand can follow. Either way, go back to
        // waiting with the last hand's board, awards and cards cleared.
        if !self.can_deal(now) {
            for seat in self.seats.iter_mut().flatten() {
                seat.in_hand = false;
            }
            self.stage = Stage::Waiting;
            self.board.clear();
            self.awards.clear();
            self.reveal = false;
            return;
        }

        let prev = self.button.unwrap_or(n - 1);
        let button = self.next_seat(prev, |s| s.in_hand).unwrap_or(players[0]);
        let (sb, bb) = if players.len() == 2 {
            let other = self.next_seat(button, |s| s.in_hand).unwrap_or(button);
            (button, other)
        } else {
            let sb = self.next_seat(button, |s| s.in_hand).unwrap_or(button);
            let bb = self.next_seat(sb, |s| s.in_hand).unwrap_or(sb);
            (sb, bb)
        };

        self.button = Some(button);
        self.hand_id += 1;
        self.deck = full_deck();
        self.deck.shuffle(&mut rand::rng());
        self.board.clear();
        self.awards.clear();
        self.reveal = false;
        self.stage = Stage::Preflop;

        let (small, big) = (self.config.small_blind, self.config.big_blind);
        let sb_name = self.seat_name(sb);
        let bb_name = self.seat_name(bb);
        let button_name = self.seat_name(button);
        self.push_log(format!("New hand. {button_name} has the button"));
        let sb_pay = small.min(self.seat(sb).stack);
        self.commit(sb, small);
        self.push_log(format!("{sb_name} posts small blind {sb_pay}"));
        let bb_pay = big.min(self.seat(bb).stack);
        self.commit(bb, big);
        self.push_log(format!("{bb_name} posts big blind {bb_pay}"));
        // A big blind posted short (all-in for less) still sets the full price,
        // so the call and minimum raise don't shrink for everyone else.
        self.current_bet = big;
        self.min_raise = big;

        let order: Vec<usize> = (1..=n)
            .map(|k| (button + k) % n)
            .filter(|i| players.contains(i))
            .collect();
        for _ in 0..2 {
            for &i in &order {
                if let Some(card) = self.deck.pop() {
                    self.seat_mut(i).hole.push(card);
                }
            }
        }

        self.action_from = bb;
        self.advance(now);
    }

    /// Gives a live player back the part of their bet nobody matched (a bet
    /// called all-in for less, or everyone folding to it). Left in, it would
    /// become a pot only they can win and be announced as a win, even for a
    /// player who lost the hand.
    fn return_uncalled_bet(&mut self) {
        let mut invested: Vec<(usize, u64)> = (0..self.seats.len())
            .filter_map(|i| self.seats[i].as_ref().map(|s| (i, s.invested)))
            .collect();
        invested.sort_unstable_by_key(|&(_, v)| std::cmp::Reverse(v));
        let Some(&(top, most)) = invested.first() else { return };
        let next = invested.get(1).map_or(0, |&(_, v)| v);
        // Chips a folded player left behind stay in the pot.
        if most <= next || !self.seat(top).live() {
            return;
        }
        let excess = most - next;
        let seat = self.seat_mut(top);
        seat.invested -= excess;
        seat.stack += excess;
        let name = self.seat_name(top);
        self.push_log(format!("Uncalled {excess} returned to {name}"));
    }

    fn build_pots(&self) -> Vec<Pot> {
        let mut levels: Vec<u64> = self
            .seats
            .iter()
            .flatten()
            .map(|s| s.invested)
            .filter(|&v| v > 0)
            .collect();
        levels.sort_unstable();
        levels.dedup();

        let mut pots: Vec<Pot> = Vec::new();
        let mut prev = 0;
        // Chips from levels no live seat reached, before any pot exists to take
        // them (the blind posters folded out of turn): they go to the next pot.
        let mut unclaimed = 0;
        for level in levels {
            let mut amount = 0;
            let mut eligible = Vec::new();
            for (i, slot) in self.seats.iter().enumerate() {
                if let Some(seat) = slot {
                    amount += seat.invested.min(level).saturating_sub(prev);
                    if seat.invested >= level && seat.live() {
                        eligible.push(i);
                    }
                }
            }
            match pots.last_mut() {
                Some(last) if eligible.is_empty() => last.amount += amount,
                None if eligible.is_empty() => unclaimed += amount,
                _ => pots.push(Pot {
                    amount: amount + std::mem::take(&mut unclaimed),
                    eligible,
                }),
            }
            prev = level;
        }
        // No live seat put chips in, so the live seats share everything.
        if unclaimed > 0 {
            let live: Vec<usize> = (0..self.seats.len())
                .filter(|&i| self.seats[i].as_ref().is_some_and(|s| s.live()))
                .collect();
            pots.push(Pot {
                amount: unclaimed,
                eligible: live,
            });
        }
        pots
    }

    fn resolve(&mut self, now: Instant) {
        let n = self.seats.len();
        let button = self.button.unwrap_or(0);
        let live = self.seats.iter().flatten().filter(|s| s.live()).count();
        self.reveal = live >= 2;

        self.return_uncalled_bet();
        let mut payouts: BTreeMap<usize, (u64, Option<&'static str>)> = BTreeMap::new();
        for pot in self.build_pots() {
            if pot.eligible.is_empty() {
                continue;
            }
            let (mut winners, hand) = if pot.eligible.len() == 1 {
                (pot.eligible.clone(), None)
            } else {
                let scored: Vec<(usize, HandScore)> = pot
                    .eligible
                    .iter()
                    .map(|&i| {
                        let mut cards = self.seat(i).hole.clone();
                        cards.extend_from_slice(&self.board);
                        (i, best_hand(&cards))
                    })
                    .collect();
                let best = scored.iter().map(|(_, score)| *score).max().expect("eligible seats");
                let winners = scored
                    .iter()
                    .filter(|(_, score)| *score == best)
                    .map(|(i, _)| *i)
                    .collect();
                (winners, Some(best.name()))
            };

            winners.sort_by_key(|&i| (i + n - button - 1) % n);
            let count = winners.len() as u64;
            let share = pot.amount / count;
            let remainder = pot.amount % count;
            for (k, &i) in winners.iter().enumerate() {
                let amount = share + u64::from((k as u64) < remainder);
                self.seat_mut(i).stack += amount;
                let entry = payouts.entry(i).or_insert((0, None));
                entry.0 += amount;
                if hand.is_some() {
                    entry.1 = hand;
                }
            }
        }

        self.awards = payouts
            .into_iter()
            .map(|(seat, (amount, hand))| Award {
                seat,
                name: self.seat_name(seat),
                amount,
                hand: hand.map(String::from),
            })
            .collect();
        let messages: Vec<String> = self
            .awards
            .iter()
            .map(|award| {
                let name = self.seat_name(award.seat);
                match &award.hand {
                    Some(hand) => format!("{name} wins {} with {hand}", award.amount),
                    None => format!("{name} wins {}", award.amount),
                }
            })
            .collect();
        for message in messages {
            self.push_log(message);
        }

        let reveal = self.reveal;
        for seat in self.seats.iter_mut().flatten() {
            seat.bet = 0;
            seat.invested = 0;
            seat.acted = false;
            seat.all_in = false;
            seat.in_hand = false;
            if seat.folded || !reveal {
                seat.hole.clear();
            }
            seat.folded = false;
        }
        for slot in self.seats.iter_mut() {
            if slot.as_ref().is_some_and(|s| s.leaving) {
                *slot = None;
            }
        }

        self.stage = Stage::Showdown;
        self.to_act = None;
        self.deadline = None;
        self.current_bet = 0;
        self.schedule_next_hand(now);
    }
}

fn random_look() -> Look {
    use rand::Rng;
    let mut rng = rand::rng();
    Look {
        character: rng.random_range(0..Look::CHARACTER_COUNT),
        tone: rng.random_range(0..Look::MIN_SWATCHES),
        hair: rng.random_range(0..Look::MIN_SWATCHES),
        accent: rng.random_range(0..Look::ACCENT_COUNT),
        hat: rng.random_range(0..Look::HAT_COUNT),
        glasses: rng.random_bool(0.3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(max_seats: usize) -> Table {
        Table::new(
            "TEST".into(),
            TableConfig {
                name: "test".into(),
                small_blind: 5,
                big_blind: 10,
                buy_in: 1000,
                max_seats,
                private: false,
            },
        )
    }

    fn sit_all(t: &mut Table, n: usize, now: Instant) {
        for i in 0..n {
            let id = format!("p{i}");
            t.connect(&id, now);
            t.sit(&id, &format!("P{i}"), Look::default(), i, now).unwrap();
        }
    }

    fn total_chips(t: &Table) -> u64 {
        t.seats.iter().flatten().map(|s| s.stack + s.invested).sum()
    }

    #[test]
    fn spectators_are_connected_players_without_a_seat() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        assert_eq!(t.spectators(), 0, "seated players aren't watching");
        t.connect("p0", now);
        assert_eq!(t.spectators(), 0, "a second tab isn't a spectator");
        t.connect("watcher", now);
        t.connect("watcher", now);
        assert_eq!(t.spectators(), 1, "one person in two tabs counts once");
        t.disconnect("watcher", now);
        assert_eq!(t.spectators(), 1);
        t.disconnect("watcher", now);
        assert_eq!(t.spectators(), 0);
    }

    #[test]
    fn seated_chat_uses_seat_name() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 1, now);
        t.chat("p0", "Someone Else", "hi");
        let msg = t.chat.back().unwrap();
        assert_eq!(msg.name, "P0");
        assert!(!msg.spectator);
    }

    #[test]
    fn chat_ids_keep_counting_once_the_oldest_messages_are_dropped() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 1, now);
        for n in 0..CHAT_CAP + 5 {
            t.chat("p0", "P0", &format!("message {n}"));
        }
        assert_eq!(t.chat.len(), CHAT_CAP);
        assert_eq!(t.chat.front().unwrap().id, 5);
        assert_eq!(t.chat.back().unwrap().id, (CHAT_CAP + 4) as u64);
        let moved = t.chat.iter().find(|m| m.text != format!("message {}", m.id));
        assert!(moved.is_none(), "an id stays with its message");
    }

    #[test]
    fn spectator_chat_is_marked() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 1, now);
        t.chat("watcher", "P0", "I fold, misclick");
        let msg = t.chat.back().unwrap();
        assert_eq!(msg.name, "P0");
        assert!(msg.spectator);
    }

    #[test]
    fn heads_up_blinds_and_preflop_order() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Preflop);
        let button = t.button.unwrap();
        assert_eq!(t.to_act, Some(button), "button acts first heads-up preflop");
        assert_eq!(t.current_bet, 10);
    }

    #[test]
    fn fold_to_single_player_awards_pot() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let start = total_chips(&t);
        t.tick(now + NEXT_HAND_DELAY);
        let first = t.to_act.unwrap();
        let id = t.seat(first).player_id.clone();
        t.act(&id, Action::Fold, now).unwrap();
        let second = t.to_act.unwrap();
        let id = t.seat(second).player_id.clone();
        t.act(&id, Action::Fold, now).unwrap();
        assert_eq!(t.stage, Stage::Showdown);
        assert_eq!(total_chips(&t), start);
        assert_eq!(t.awards.len(), 1);
        // The big blind's 5 nobody called goes back; the win is the blinds that were matched.
        assert_eq!(t.awards[0].amount, 10);
        assert!(t.log.iter().any(|l| l.starts_with("Uncalled 5 returned to ")));
    }

    #[test]
    fn an_uncalled_bet_is_returned_not_announced_as_a_win() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        t.seat_mut(0).stack = 300;
        let start = total_chips(&t);
        t.tick(now + NEXT_HAND_DELAY);
        // The short stack calls until the big stack moves all-in, then calls all-in for less.
        while t.stage != Stage::Showdown {
            let action = if t.to_act == Some(0) {
                Action::Call
            } else {
                Action::AllIn
            };
            act_as(&mut t, action, now).unwrap();
        }
        assert_eq!(total_chips(&t), start);
        assert!(t.log.iter().any(|l| l == "Uncalled 700 returned to P1"));
        let won: u64 = t.awards.iter().map(|a| a.amount).sum();
        assert_eq!(won, 600, "only the matched 300 each is won");
        assert_eq!(t.seat(1).stack + t.seat(0).stack, 1300);
    }

    #[test]
    fn all_in_runs_out_to_showdown_and_conserves_chips() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let start = total_chips(&t);
        t.tick(now + NEXT_HAND_DELAY);
        for _ in 0..3 {
            let idx = t.to_act.unwrap();
            let id = t.seat(idx).player_id.clone();
            t.act(&id, Action::AllIn, now).unwrap();
        }
        assert_eq!(t.stage, Stage::Showdown);
        assert_eq!(t.board.len(), 5);
        assert_eq!(total_chips(&t), start);
    }

    #[test]
    fn short_all_in_creates_side_pot() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.seat_mut(0).stack = 100;
        let start = total_chips(&t);
        t.tick(now + NEXT_HAND_DELAY);
        for _ in 0..3 {
            let idx = t.to_act.unwrap();
            let id = t.seat(idx).player_id.clone();
            t.act(&id, Action::AllIn, now).unwrap();
        }
        assert_eq!(total_chips(&t), start);
        assert_eq!(t.stage, Stage::Showdown);
    }

    #[test]
    fn nobody_can_raise_when_every_opponent_is_all_in() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        t.tick(now + NEXT_HAND_DELAY);
        let short = t.to_act.unwrap();
        let big = 1 - short;
        t.seat_mut(short).stack = 290;
        act_as(&mut t, Action::AllIn, now).unwrap();
        assert_eq!(t.to_act, Some(big));

        let view = actions_for(&t, big, now);
        assert!(!view.can_raise, "no raise controls against an all-in opponent");
        let err = act_as(&mut t, Action::Raise { amount: 800 }, now).unwrap_err();
        assert!(err.contains("Everyone else is all-in"), "{err}");
        for _ in 0..50 {
            let action = t.bot_action(big);
            assert!(
                matches!(action, Action::Call | Action::Fold),
                "bots never raise here: {action:?}"
            );
        }

        // All-in can only match the all-in player.
        act_as(&mut t, Action::AllIn, now).unwrap();
        let name = format!("P{big} calls ");
        assert!(t.log.iter().any(|l| l.starts_with(&name)), "{:?}", t.log);
        let raise = format!("P{big} raises");
        assert!(!t.log.iter().any(|l| l.starts_with(&raise)), "{:?}", t.log);
    }

    #[test]
    fn min_raise_is_enforced() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.tick(now + NEXT_HAND_DELAY);
        let idx = t.to_act.unwrap();
        let id = t.seat(idx).player_id.clone();
        assert!(t.act(&id, Action::Raise { amount: 15 }, now).is_err());
        assert!(t.act(&id, Action::Raise { amount: 20 }, now).is_ok());
    }

    fn actions_for(t: &Table, idx: usize, now: Instant) -> ActionsView {
        let id = t.seat(idx).player_id.clone();
        t.view(Some(&id), 0, now).actions.unwrap()
    }

    fn act_as(t: &mut Table, action: Action, now: Instant) -> Result<(), String> {
        let id = t.seat(t.to_act.unwrap()).player_id.clone();
        t.act(&id, action, now)
    }

    /// Seats 0..3 with blinds 5/10, where the first two to act raise to 100 and
    /// call. Returns the seats of the raiser, the caller and the third player.
    fn raise_and_call_to_100(t: &mut Table, now: Instant) -> (usize, usize, usize) {
        sit_all(t, 3, now);
        t.tick(now + NEXT_HAND_DELAY);
        let a = t.to_act.unwrap();
        act_as(t, Action::Raise { amount: 100 }, now).unwrap();
        let b = t.to_act.unwrap();
        act_as(t, Action::Call, now).unwrap();
        let c = t.to_act.unwrap();
        (a, b, c)
    }

    #[test]
    fn incomplete_all_in_raise_does_not_reopen_betting() {
        let now = Instant::now();
        let mut t = table(6);
        let (a, b, c) = raise_and_call_to_100(&mut t, now);
        // C has 110 behind in total: an all-in 10 short of a full raise.
        let s = t.seat_mut(c);
        s.stack = 110 - s.bet;
        act_as(&mut t, Action::AllIn, now).unwrap();
        assert_eq!(t.current_bet, 110);
        assert_eq!(t.min_raise, 90, "an incomplete raise keeps the full-raise size");

        assert_eq!(t.to_act, Some(a));
        let view = actions_for(&t, a, now);
        assert!(!view.can_raise);
        assert_eq!(view.to_call, 10);
        assert!(act_as(&mut t, Action::Raise { amount: 210 }, now).is_err());
        assert!(act_as(&mut t, Action::AllIn, now).is_err());
        act_as(&mut t, Action::Call, now).unwrap();

        assert_eq!(t.to_act, Some(b));
        assert!(act_as(&mut t, Action::Raise { amount: 210 }, now).is_err());
        act_as(&mut t, Action::Call, now).unwrap();

        assert_eq!(t.stage, Stage::Flop, "the round closes once both have called");
    }

    #[test]
    fn full_all_in_raise_reopens_betting() {
        let now = Instant::now();
        let mut t = table(6);
        let (a, _, c) = raise_and_call_to_100(&mut t, now);
        let s = t.seat_mut(c);
        s.stack = 190 - s.bet;
        act_as(&mut t, Action::AllIn, now).unwrap();
        assert_eq!(t.to_act, Some(a));
        assert!(actions_for(&t, a, now).can_raise);
        act_as(&mut t, Action::Raise { amount: 280 }, now).unwrap();
    }

    #[test]
    fn incomplete_raises_adding_up_to_a_full_raise_reopen_betting() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 4, now);
        t.tick(now + NEXT_HAND_DELAY);
        let a = t.to_act.unwrap();
        act_as(&mut t, Action::Raise { amount: 100 }, now).unwrap();
        // The next two players each go all-in for 50 more: incomplete alone,
        // a full 100-chip raise over A's bet together.
        for total in [150, 200] {
            let idx = t.to_act.unwrap();
            let s = t.seat_mut(idx);
            s.stack = total - s.bet;
            act_as(&mut t, Action::AllIn, now).unwrap();
        }
        // The big blind hasn't acted yet, so it can raise either way.
        assert!(actions_for(&t, t.to_act.unwrap(), now).can_raise);
        act_as(&mut t, Action::Call, now).unwrap();
        assert_eq!(t.to_act, Some(a));
        assert!(actions_for(&t, a, now).can_raise);
    }

    #[test]
    fn short_big_blind_keeps_the_full_call_price_and_min_raise() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        // The first hand puts the button on seat 0, so seat 2 posts the big blind.
        t.seat_mut(2).stack = 3;
        let start = total_chips(&t);
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!((t.button, t.seat(2).bet), (Some(0), 3));
        assert!(t.seat(2).all_in);
        assert_eq!(t.current_bet, 10);
        assert_eq!(t.min_raise, 10);

        assert_eq!(t.to_act, Some(0));
        let view = actions_for(&t, 0, now);
        assert_eq!((view.to_call, view.min_raise_to), (10, 20));
        act_as(&mut t, Action::Call, now).unwrap();
        assert_eq!(t.to_act, Some(1));
        assert_eq!(actions_for(&t, 1, now).to_call, 5, "the small blind completes to 10");
        act_as(&mut t, Action::Call, now).unwrap();
        assert_eq!(t.stage, Stage::Flop);
        let pot: u64 = t.seats.iter().flatten().map(|s| s.invested).sum();
        assert_eq!(pot, 23);
        assert_eq!(total_chips(&t), start);
    }

    #[test]
    fn short_big_blind_heads_up_leaves_the_covering_small_blind_nothing_to_do() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        // Heads-up the button (seat 0) posts the small blind, seat 1 the big.
        t.seat_mut(1).stack = 3;
        let start = total_chips(&t);
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Showdown, "both covered, the board runs out");
        assert_eq!(t.board.len(), 5);
        let left: u64 = t.seats.iter().flatten().map(|s| s.stack).sum();
        assert_eq!(left, start, "the small blind's extra 2 comes back");
    }

    #[test]
    fn short_all_in_opening_bet_lets_checked_players_raise() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.tick(now + NEXT_HAND_DELAY);
        // Everyone limps preflop so the flop opens with no bet.
        act_as(&mut t, Action::Call, now).unwrap();
        act_as(&mut t, Action::Call, now).unwrap();
        act_as(&mut t, Action::Check, now).unwrap();
        assert_eq!(t.stage, Stage::Flop);

        let a = t.to_act.unwrap();
        act_as(&mut t, Action::Check, now).unwrap();
        // B opens all-in for 5, half the big blind.
        let b = t.to_act.unwrap();
        t.seat_mut(b).stack = 5;
        act_as(&mut t, Action::AllIn, now).unwrap();
        assert_eq!(t.current_bet, 5);
        assert_eq!(t.min_raise, 10, "a short bet doesn't lower the raise size");

        act_as(&mut t, Action::Call, now).unwrap();
        assert_eq!(t.to_act, Some(a));
        let view = actions_for(&t, a, now);
        assert!(
            view.can_raise,
            "a player who only checked may raise a short opening bet"
        );
        assert_eq!(view.min_raise_to, 15);
        act_as(&mut t, Action::Raise { amount: 15 }, now).unwrap();
    }

    #[test]
    fn side_pots_split_by_contribution() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        for (i, invested) in [100u64, 300, 300].into_iter().enumerate() {
            let seat = t.seat_mut(i);
            seat.invested = invested;
            seat.in_hand = true;
        }
        let pots = t.build_pots();
        assert_eq!(pots.len(), 2);
        assert_eq!(pots[0].amount, 300);
        assert_eq!(pots[0].eligible, vec![0, 1, 2]);
        assert_eq!(pots[1].amount, 400);
        assert_eq!(pots[1].eligible, vec![1, 2]);
    }

    #[test]
    fn bots_play_hands_to_completion() {
        let mut now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 1, now);
        for _ in 0..4 {
            t.seat_bot(now).unwrap();
        }
        let start = total_chips(&t);
        // Distinct hands that reached a showdown: a single showdown lasts many
        // ticks, so counting ticks would stop during the first hand.
        let mut finished = std::collections::BTreeSet::new();
        for _ in 0..4000 {
            now += Duration::from_millis(250);
            if t.to_act == Some(0) {
                let action = if t.current_bet == t.seat(0).bet {
                    Action::Check
                } else {
                    Action::Fold
                };
                t.act("p0", action, now).unwrap();
            }
            t.tick(now);
            if t.stage == Stage::Showdown {
                finished.insert(t.hand_id);
            }
            assert_eq!(total_chips(&t), start, "chips must be conserved");
            if finished.len() >= 5 {
                break;
            }
        }
        assert!(
            finished.len() >= 5,
            "bots should finish several hands, got {}",
            finished.len()
        );
    }

    #[test]
    fn side_pots_split_by_how_much_each_live_player_put_in() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 4, now);
        for (i, invested) in [100, 1000, 1000, 50].into_iter().enumerate() {
            let seat = t.seat_mut(i);
            seat.in_hand = true;
            seat.invested = invested;
        }
        t.seat_mut(3).folded = true;

        // Totals per group of eligible players: the folded 50 is its own level, so
        // the main pot can come as two pots for the same players.
        let mut pots: BTreeMap<Vec<usize>, u64> = BTreeMap::new();
        for pot in t.build_pots() {
            *pots.entry(pot.eligible).or_default() += pot.amount;
        }
        // The folded 50 stays in the main pot, which the short stack can win.
        assert_eq!(pots, BTreeMap::from([(vec![0, 1, 2], 350), (vec![1, 2], 1800)]));
    }

    #[test]
    fn timeout_folds_when_facing_bet() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.tick(now + NEXT_HAND_DELAY);
        let idx = t.to_act.unwrap();
        t.tick(now + NEXT_HAND_DELAY + ACTION_TIMEOUT + Duration::from_secs(1));
        assert!(t.seat(idx).folded);
    }

    /// Plays until the hand in progress ends, everyone present checking or
    /// calling.
    fn finish_hand(t: &mut Table, mut now: Instant) -> Instant {
        while t.stage.is_betting() {
            now += Duration::from_millis(250);
            if let Some(idx) = t
                .to_act
                .filter(|&i| t.seat(i).away_since.is_none() && t.seat(i).sitting_out_since.is_none())
            {
                t.take_action(idx, Action::Call, now);
            } else {
                t.tick(now);
            }
        }
        now
    }

    #[test]
    fn away_player_sits_out_and_keeps_their_stack() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.disconnect("p0", now);
        let now = now + AWAY_GRACE.max(NEXT_HAND_DELAY);
        assert!(t.seat(0).is_away(now));
        t.tick(now);
        assert!(t.stage.is_betting());
        assert!(!t.seat(0).in_hand, "an away player is not dealt in");
        finish_hand(&mut t, now);
        assert_eq!(t.seat(0).stack, 1000, "an away player pays no blinds");
    }

    #[test]
    fn a_quick_reconnect_keeps_the_hand() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let now = now + NEXT_HAND_DELAY;
        t.tick(now);
        let idx = t.to_act.unwrap();
        let id = format!("p{idx}");
        t.disconnect(&id, now);
        assert!(!t.tick(now + AWAY_GRACE - Duration::from_secs(1)));
        assert!(!t.seat(idx).folded, "a reload within the grace period doesn't fold");
        t.connect(&id, now + AWAY_GRACE - Duration::from_millis(500));
        t.tick(now + AWAY_GRACE + Duration::from_secs(1));
        assert!(!t.seat(idx).folded);
        assert_eq!(t.to_act, Some(idx));
    }

    #[test]
    fn away_player_is_acted_for_after_the_grace_period() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let now = now + NEXT_HAND_DELAY;
        t.tick(now);
        let idx = t.to_act.unwrap();
        t.disconnect(&format!("p{idx}"), now);
        assert!(t.tick(now + AWAY_GRACE));
        assert!(t.seat(idx).folded, "facing the big blind, an away player folds");
        assert_ne!(t.to_act, Some(idx));
    }

    #[test]
    fn reconnecting_deals_an_away_player_back_in() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        t.connect("p0", now);
        t.disconnect("p0", now);
        assert!(t.seat(0).away_since.is_none(), "another connection is still open");
        t.disconnect("p0", now);
        let later = now + AWAY_GRACE;
        assert!(t.seat(0).is_away(later));
        t.tick(later);
        assert_ne!(t.stage, Stage::Preflop, "one dealable player can't start a hand");

        t.connect("p0", later);
        assert!(t.seat(0).away_since.is_none());
        t.tick(later + NEXT_HAND_DELAY);
        assert!(t.seat(0).in_hand);
    }

    #[test]
    fn a_long_absence_frees_the_seat() {
        let now = Instant::now();
        let mut t = table(2);
        sit_all(&mut t, 2, now);
        t.connect("watcher", now);
        t.disconnect("p0", now);
        t.tick(now + AWAY_SEAT_TIMEOUT - Duration::from_secs(1));
        assert!(t.seats[0].is_some());
        let later = finish_hand(&mut t, now + AWAY_SEAT_TIMEOUT);
        t.tick(later);
        assert!(t.seats[0].is_none(), "the seat opens for someone else");
    }

    #[test]
    fn the_award_keeps_the_winners_name_when_someone_takes_their_seat() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.tick(now + NEXT_HAND_DELAY);
        let now = now + NEXT_HAND_DELAY;
        act_as(&mut t, Action::Fold, now).unwrap();
        act_as(&mut t, Action::Fold, now).unwrap();
        assert_eq!(t.stage, Stage::Showdown);
        let winner = t.awards[0].seat;
        let name = format!("P{winner}");
        assert_eq!(t.awards[0].name, name);

        t.stand(&format!("p{winner}"), now).unwrap();
        t.connect("zed", now);
        t.sit("zed", "Zed", Look::default(), winner, now).unwrap();
        let view = t.view(Some("zed"), 0, now);
        assert_eq!(
            view.awards[0].name, name,
            "the banner still credits the winner, not Zed"
        );
    }

    #[test]
    fn table_returns_to_waiting_after_the_winner_stands() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        t.tick(now + NEXT_HAND_DELAY);
        let now = now + NEXT_HAND_DELAY;
        act_as(&mut t, Action::Fold, now).unwrap();
        assert_eq!(t.stage, Stage::Showdown);
        let winner = t.awards[0].seat;
        t.stand(&format!("p{winner}"), now).unwrap();

        t.tick(now + NEXT_HAND_DELAY / 2);
        assert_eq!(t.stage, Stage::Showdown, "the result stays up for the delay");
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Waiting);
        assert!(t.awards.is_empty(), "no award names the emptied seat");
        assert!(t.board.is_empty());
        assert!(t.next_hand_at.is_none());

        t.tick(now + Duration::from_secs(600));
        assert_eq!(t.stage, Stage::Waiting, "and it stays waiting");
    }

    #[test]
    fn a_bust_clears_the_revealed_cards_once_no_hand_can_follow() {
        let start = Instant::now();
        let now = start + NEXT_HAND_DELAY;
        // Two equal stacks all-in: one busts unless they split, so deal again on a split.
        let mut t = (0..50)
            .map(|_| {
                let mut t = table(6);
                sit_all(&mut t, 2, start);
                t.tick(now);
                act_as(&mut t, Action::AllIn, now).unwrap();
                act_as(&mut t, Action::Call, now).unwrap();
                t
            })
            .find(|t| t.seats.iter().flatten().any(|s| s.stack == 0))
            .expect("someone busts within 50 all-ins");
        assert_eq!(t.stage, Stage::Showdown);
        assert!(t.reveal);
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Waiting);
        assert!(!t.reveal);
        assert!(t.board.is_empty());
        assert!(t.awards.is_empty());
        assert!(
            t.seats.iter().flatten().all(|s| s.hole.is_empty()),
            "nobody's cards stay face up"
        );
    }

    #[test]
    fn a_player_sitting_down_during_the_last_showdown_starts_a_hand() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 2, now);
        t.tick(now + NEXT_HAND_DELAY);
        let now = now + NEXT_HAND_DELAY;
        act_as(&mut t, Action::Fold, now).unwrap();
        t.stand("p1", now).unwrap();
        t.connect("p2", now);
        t.sit("p2", "P2", Look::default(), 2, now).unwrap();
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Preflop);
    }

    #[test]
    fn no_hand_is_dealt_while_nobody_is_connected() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 1, now);
        for _ in 0..2 {
            t.seat_bot(now).unwrap();
        }
        assert!(t.next_hand_at.is_some());
        t.disconnect("p0", now);
        assert!(t.next_hand_at.is_none());
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Waiting);

        t.connect("p0", now);
        t.tick(now + NEXT_HAND_DELAY * 2);
        assert!(t.stage.is_betting());
    }

    /// Plays the hand in progress to the end, letting the timer run out
    /// whenever it's `idle`'s turn and calling for everyone else.
    fn finish_hand_idling(t: &mut Table, idle: usize, mut now: Instant) -> Instant {
        while t.stage.is_betting() {
            match t.to_act {
                Some(idx) if idx == idle && t.seat(idx).sitting_out_since.is_none() => {
                    now = t.deadline.unwrap();
                    t.tick(now);
                }
                Some(idx) if idx != idle => {
                    now += Duration::from_millis(250);
                    t.take_action(idx, Action::Call, now);
                }
                _ => {
                    now += Duration::from_millis(250);
                    t.tick(now);
                }
            }
        }
        now
    }

    /// Deals the next hand.
    fn deal(t: &mut Table, now: Instant) -> Instant {
        let now = now + NEXT_HAND_DELAY;
        t.tick(now);
        assert!(t.stage.is_betting());
        now
    }

    #[test]
    fn an_idle_player_sits_out_after_repeated_timeouts() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let mut now = now;
        while t.seat(0).sitting_out_since.is_none() {
            now = deal(&mut t, now);
            now = finish_hand_idling(&mut t, 0, now);
        }
        assert_eq!(t.seat(0).timeouts, IDLE_TIMEOUTS);

        let stack = t.seat(0).stack;
        now = deal(&mut t, now);
        assert!(!t.seat(0).in_hand, "a player sitting out is not dealt in");
        finish_hand(&mut t, now);
        assert_eq!(t.seat(0).stack, stack, "a player sitting out pays no blinds");
    }

    #[test]
    fn acting_resets_the_timeout_count() {
        let now = Instant::now();
        let mut t = table(2);
        sit_all(&mut t, 2, now);
        let mut now = now;
        // Time out every other hand, acting in the hands between.
        for hand in 0..2 * IDLE_TIMEOUTS {
            now = deal(&mut t, now);
            if hand % 2 == 0 {
                now = finish_hand_idling(&mut t, 0, now);
            } else {
                while t.stage.is_betting() {
                    let idx = t.to_act.unwrap();
                    now += Duration::from_millis(250);
                    let action = if t.current_bet > t.seat(idx).bet {
                        Action::Call
                    } else {
                        Action::Check
                    };
                    t.act(&format!("p{idx}"), action, now).unwrap();
                }
            }
            assert!(
                t.seat(0).sitting_out_since.is_none(),
                "timeouts between actions don't add up"
            );
        }
    }

    #[test]
    fn sitting_in_deals_an_idle_player_back_in_but_reconnecting_does_not() {
        let now = Instant::now();
        let mut t = table(2);
        sit_all(&mut t, 2, now);
        let mut now = now;
        while t.seat(0).sitting_out_since.is_none() {
            now = deal(&mut t, now);
            now = finish_hand_idling(&mut t, 0, now);
        }
        now += NEXT_HAND_DELAY;
        t.tick(now);
        assert_eq!(t.stage, Stage::Waiting, "one player left can't start a hand");

        t.disconnect("p0", now);
        t.connect("p0", now);
        t.tick(now + NEXT_HAND_DELAY);
        assert!(
            !t.stage.is_betting(),
            "the client reconnecting on its own isn't coming back"
        );

        t.sit_in("p0", now).unwrap();
        assert_eq!(t.seat(0).timeouts, 0);
        deal(&mut t, now);
        assert!(t.seat(0).in_hand);
    }

    #[test]
    fn sitting_out_too_long_frees_the_seat() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let mut now = now;
        while t.seat(0).sitting_out_since.is_none() {
            now = deal(&mut t, now);
            now = finish_hand_idling(&mut t, 0, now);
        }
        let since = t.seat(0).sitting_out_since.unwrap();
        let later = finish_hand(&mut t, since + AWAY_SEAT_TIMEOUT);
        t.tick(later);
        assert!(t.seats[0].is_none(), "the seat opens for someone else");
    }

    /// Deals a hand and has everyone else call until it's `idx`'s turn.
    fn deal_until_turn(t: &mut Table, idx: usize, mut now: Instant) -> Instant {
        now = deal(t, now);
        while let Some(other) = t.to_act.filter(|&i| i != idx) {
            now += Duration::from_millis(250);
            t.take_action(other, Action::Call, now);
        }
        assert_eq!(t.to_act, Some(idx));
        now
    }

    #[test]
    fn sit_in_is_refused_unless_sitting_out() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let mut now = now;
        for _ in 0..IDLE_TIMEOUTS {
            assert!(t.sit_in("p0", now).is_err(), "sitIn can't reset the timeout count");
            now = deal(&mut t, now);
            now = finish_hand_idling(&mut t, 0, now);
        }
        assert!(t.seat(0).sitting_out_since.is_some());
        assert!(t.sit_in("p0", now).is_ok());
    }

    #[test]
    fn a_timeout_after_a_dropped_connection_is_not_idling() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let now = deal_until_turn(&mut t, 0, now);
        let deadline = t.deadline.unwrap();
        t.disconnect("p0", deadline - Duration::from_secs(1));
        t.tick(deadline);
        assert_eq!(t.seat(0).timeouts, 0, "a network blip doesn't count toward sitting out");
        t.connect("p0", now);
    }

    #[test]
    fn acting_while_sitting_out_mid_hand_sits_back_in() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        let now = deal_until_turn(&mut t, 0, now);
        t.seat_mut(0).timeouts = IDLE_TIMEOUTS;
        t.seat_mut(0).sitting_out_since = Some(now);
        t.act("p0", Action::Call, now).unwrap();
        assert!(t.seat(0).sitting_out_since.is_none());
        assert_eq!(t.seat(0).timeouts, 0);
        let now = finish_hand(&mut t, now);
        deal(&mut t, now);
        assert!(t.seat(0).in_hand);
    }

    #[test]
    fn reconnecting_while_sitting_out_does_not_say_back() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.seat_mut(0).sitting_out_since = Some(now);
        t.disconnect("p0", now);
        t.connect("p0", now + AWAY_GRACE);
        assert!(!t.log.iter().any(|line| line.ends_with("is back")));
    }

    #[test]
    fn spectators_cannot_add_or_remove_bots() {
        let now = Instant::now();
        let mut t = table(6);
        t.connect("watcher", now);
        assert!(t.add_bot("watcher", now).is_err(), "a spectator can't add a bot");
        assert!(t.seats.iter().all(Option::is_none), "and no bots-only game starts");

        sit_all(&mut t, 1, now);
        t.add_bot("p0", now).unwrap();
        t.add_bot("p0", now).unwrap();
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Preflop);
        assert!(t.remove_bots("watcher", now).is_err(), "a spectator can't remove bots");
        assert!(
            t.seats.iter().flatten().filter(|s| !s.folded).count() == 3,
            "nobody is folded out"
        );

        t.remove_bots("p0", now).unwrap();
        assert!(
            t.seats
                .iter()
                .flatten()
                .filter(|s| s.player_id.starts_with("bot:"))
                .all(|s| s.folded)
        );
    }

    fn bot_names(t: &Table) -> Vec<String> {
        t.seats
            .iter()
            .flatten()
            .filter(|s| s.player_id.starts_with("bot:"))
            .map(|s| s.name.clone())
            .collect()
    }

    #[test]
    fn a_new_bot_takes_a_name_no_seated_bot_uses() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 1, now);
        t.add_bot("p0", now).unwrap();
        t.add_bot("p0", now).unwrap();
        assert_eq!(bot_names(&t), ["Ace", "Bluff"]);

        // Ace busts and leaves; the next bot must not be a second Bluff.
        let ace = t
            .seats
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.name == "Ace"))
            .unwrap();
        t.seats[ace] = None;
        t.add_bot("p0", now).unwrap();
        let mut names = bot_names(&t);
        names.sort();
        assert_eq!(names, ["Ace", "Bluff"]);
    }

    #[test]
    fn bot_names_stay_unique_past_the_end_of_the_list() {
        let now = Instant::now();
        let mut t = table(9);
        sit_all(&mut t, 1, now);
        for _ in 0..8 {
            t.add_bot("p0", now).unwrap();
        }
        let names = bot_names(&t);
        assert_eq!(names[6..], ["Ace 2", "Bluff 2"]);
        let unique: std::collections::HashSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len());
    }

    /// One connected human and two bots, waiting for the first hand.
    fn human_and_two_bots(now: Instant) -> Table {
        let mut t = table(6);
        sit_all(&mut t, 1, now);
        t.add_bot("p0", now).unwrap();
        t.add_bot("p0", now).unwrap();
        t
    }

    #[test]
    fn bots_do_not_play_while_the_only_human_sits_out() {
        let now = Instant::now();
        let mut t = human_and_two_bots(now);
        t.seat_mut(0).sitting_out_since = Some(now);
        t.schedule_next_hand(now);
        assert!(t.next_hand_at.is_none());
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Waiting);
    }

    #[test]
    fn bots_do_not_play_once_the_only_human_is_busted() {
        let now = Instant::now();
        let mut t = human_and_two_bots(now);
        t.seat_mut(0).stack = 0;
        t.schedule_next_hand(now);
        assert!(t.next_hand_at.is_none());
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.stage, Stage::Waiting);
    }

    #[test]
    fn bots_do_not_start_a_hand_after_the_only_human_goes_away() {
        let now = Instant::now();
        let mut t = human_and_two_bots(now);
        t.connect("watcher", now);
        assert!(t.next_hand_at.is_some());
        t.disconnect("p0", now);
        // Still scheduled during the grace period, but away by deal time.
        t.tick(now + NEXT_HAND_DELAY.max(AWAY_GRACE));
        assert_eq!(t.stage, Stage::Waiting);
        assert!(t.seats.iter().flatten().all(|s| !s.in_hand));
    }

    #[test]
    fn standing_mid_hand_clears_the_bots_and_revokes_bot_controls() {
        let now = Instant::now();
        let mut t = human_and_two_bots(now);
        t.tick(now + NEXT_HAND_DELAY);
        assert!(t.stage.is_betting());
        t.stand("p0", now).unwrap();
        // Everyone folds, so the hand ends at once and the seats empty out.
        assert!(!t.stage.is_betting(), "the bots don't play on without the human");
        assert!(
            t.seats.iter().flatten().all(|s| s.leaving),
            "nobody keeps a seat, bots included"
        );
        t.tick(now + NEXT_HAND_DELAY * 2);
        assert!(!t.stage.is_betting(), "and no bots-only hand follows");
        assert!(t.add_bot("p0", now).is_err());
        assert!(t.remove_bots("p0", now).is_err());
    }

    #[test]
    fn bots_stop_after_the_last_human_stands_out_of_turn() {
        let now = Instant::now();
        let mut t = human_and_two_bots(now);
        t.tick(now + NEXT_HAND_DELAY);
        act_as(&mut t, Action::Call, now).unwrap();
        assert!(t.stage.is_betting());
        assert!(t.is_bot(t.to_act.unwrap()), "a bot is to act when the human stands");
        t.stand("p0", now).unwrap();

        let mut clock = now;
        let mut hands = 0;
        let mut last_hand = t.hand_id;
        while clock < now + Duration::from_secs(600) {
            clock += Duration::from_millis(500);
            t.tick(clock);
            if t.hand_id != last_hand {
                hands += 1;
                last_hand = t.hand_id;
            }
        }
        assert_eq!(hands, 0, "no hand is dealt once the human is gone");
        assert!(t.seats.iter().all(|s| s.is_none()), "the bots leave with the human");
        assert_eq!(t.summary().players, 0);
    }

    #[test]
    fn standing_while_all_in_keeps_the_hand_to_showdown() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.tick(now + NEXT_HAND_DELAY);
        let shorty = t.to_act.unwrap();
        t.seat_mut(shorty).stack = 100;
        let start = total_chips(&t);
        act_as(&mut t, Action::AllIn, now).unwrap();
        act_as(&mut t, Action::Call, now).unwrap();
        act_as(&mut t, Action::Call, now).unwrap();
        assert_eq!(t.stage, Stage::Flop, "two players with chips play on");

        let id = t.seat(shorty).player_id.clone();
        t.stand(&id, now).unwrap();
        let seat = t.seat(shorty);
        assert!(seat.leaving, "the seat is freed once the hand ends");
        assert!(seat.live(), "committed chips stay in the pot for showdown");
        assert!(t.stage.is_betting(), "the others play on");

        while t.stage.is_betting() {
            act_as(&mut t, Action::Check, now).unwrap();
        }
        assert_eq!(t.stage, Stage::Showdown);
        assert_eq!(t.board.len(), 5);
        assert!(t.seats[shorty].is_none(), "the seat empties after the hand");
        let left: u64 = t.seats.iter().flatten().map(|s| s.stack).sum();
        let shorty_won: u64 = t.awards.iter().filter(|a| a.seat == shorty).map(|a| a.amount).sum();
        assert_eq!(left + shorty_won, start, "only the leaver's winnings leave with them");
    }

    #[test]
    fn removing_the_blind_posting_bots_awards_the_blinds_to_the_human() {
        let now = Instant::now();
        let mut t = human_and_two_bots(now);
        t.tick(now + NEXT_HAND_DELAY);
        assert_eq!(t.to_act, Some(0), "the human on the button acts first 3-handed");
        assert_eq!(t.seat(0).invested, 0);
        t.remove_bots("p0", now).unwrap();
        assert_eq!(t.stage, Stage::Showdown);
        assert_eq!(t.seat(0).stack, 1015, "the blinds go to the last live seat");
        assert_eq!(t.awards.len(), 1);
        assert_eq!((t.awards[0].seat, t.awards[0].amount), (0, 15));
        assert!(t.log.iter().any(|l| l == "P0 wins 15"));
    }

    #[test]
    fn blind_posters_standing_before_utg_folds_conserves_chips() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 4, now);
        let start = total_chips(&t);
        t.tick(now + NEXT_HAND_DELAY);
        let button = t.button.unwrap();
        let (sb, bb) = ((button + 1) % 4, (button + 2) % 4);
        let utg = t.to_act.unwrap();
        assert_eq!(utg, (button + 3) % 4);
        let sb_id = t.seat(sb).player_id.clone();
        let bb_id = t.seat(bb).player_id.clone();
        t.stand(&sb_id, now).unwrap();
        t.stand(&bb_id, now).unwrap();
        act_as(&mut t, Action::Fold, now).unwrap();
        assert_eq!(t.stage, Stage::Showdown);
        assert_eq!(t.awards.len(), 1);
        assert_eq!((t.awards[0].seat, t.awards[0].amount), (button, 15));
        let left: u64 = t.seats.iter().flatten().map(|s| s.stack).sum();
        assert_eq!(left + 995 + 990, start, "no chips are created or destroyed");
    }

    #[test]
    fn standing_twice_mid_hand_logs_the_departure_once() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.tick(now + NEXT_HAND_DELAY);
        assert!(t.stage.is_betting());
        t.stand("p0", now).unwrap();
        assert!(t.seat(0).leaving);
        t.stand("p0", now).unwrap();
        let departures = t.log.iter().filter(|l| l.ends_with("leaves the table")).count();
        assert_eq!(departures, 1);
    }

    #[test]
    fn a_player_who_stood_mid_hand_cannot_manage_bots() {
        let now = Instant::now();
        let mut t = table(6);
        sit_all(&mut t, 3, now);
        t.add_bot("p0", now).unwrap();
        t.tick(now + NEXT_HAND_DELAY);
        assert!(t.stage.is_betting());
        t.stand("p0", now).unwrap();
        assert!(t.stage.is_betting(), "the others play on");
        assert!(t.seat(0).leaving, "the seat stays until the hand ends");
        assert!(t.add_bot("p0", now).is_err());
        assert!(t.remove_bots("p0", now).is_err());
        assert!(
            t.seats
                .iter()
                .flatten()
                .any(|s| s.player_id.starts_with("bot:") && !s.folded)
        );
    }
}
