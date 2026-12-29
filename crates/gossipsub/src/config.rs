// The numbers that a gossipsub node goes by. Times are in milliseconds.

/// The sizes, limits and times of the protocol.
#[derive(Clone, Copy)]
pub struct Config {
    /// How many peers a mesh should have, and below and above which numbers it is changed.
    pub degree: usize,
    pub degree_low: usize,
    pub degree_high: usize,
    /// How many peers keep their place for their score when a mesh is cut, and how many
    /// this side should have dialed itself.
    pub degree_score: usize,
    pub degree_out: usize,
    /// How many peers outside a mesh hear of new messages, at least and as a share.
    pub degree_lazy: usize,
    pub gossip_factor: f64,
    /// For how many heartbeats messages are kept, and for how many they are announced.
    pub history_length: u64,
    pub history_gossip: u64,
    /// How long a message counts as seen.
    pub seen_ttl: u64,
    /// How long the peers for topics are kept to which this side only publishes.
    pub fanout_ttl: u64,
    /// How long two peers stay out of each other's mesh after one has left it, and the
    /// same after it has left the topic.
    pub prune_backoff: u64,
    pub unsubscribe_backoff: u64,
    /// How much longer this side waits before it grafts such a peer itself: a heartbeat.
    pub backoff_slack: u64,
    /// A peer that comes back sooner than this is punished twice.
    pub graft_flood: u64,
    /// How many announcements of a peer are read between two heartbeats, and for how many
    /// messages it is asked.
    pub most_ihave_messages: u32,
    pub most_ihave_ids: usize,
    /// How often a peer gets the same message when it asks.
    pub retransmissions: u32,
    /// How long a peer has for a message that it was asked for.
    pub iwant_followup: u64,
    /// Every so many heartbeats, a mesh of bad peers gets so many better ones.
    pub opportunistic_ticks: u64,
    pub opportunistic_peers: usize,
    /// Every so many heartbeats, a mesh whose messages are timed can swap its slowest peer
    /// for another one. With 0 it never does.
    pub swap_ticks: u64,
    /// By how many milliseconds a peer has to be slower than the fastest one for that.
    pub swap_gap: f64,
    /// From this size on, peers hear that a message needn't be sent again.
    pub idontwant_size: usize,
    /// Whether this side's own messages go to all good peers, and not just to the mesh.
    pub flood_publish: bool,
    /// An RPC is cut before it gets larger, if it can be.
    pub largest_rpc: usize,
    /// How many topics are known, of this side or of its peers.
    pub most_topics: usize,
    /// How many messages may wait for a verdict, and how many bytes they may have. One
    /// that has no room is dropped as if it had never come. Of four peers or more, each can
    /// take a quarter of the room, and topics that aren't vital leave a quarter of the
    /// messages and half of the bytes to those that are.
    pub most_pending: usize,
    pub most_pending_bytes: usize,
    /// How many bytes all peers together can send without use at once, and in a second:
    /// messages that are not accepted, and copies that were packed in another way. They count
    /// as `Rules::size` says, and 1024 more for each. Beyond that, a peer has to wait that has
    /// sent more than one part of 32, and only exact copies of it are still taken. All peers at
    /// one address count as one here.
    pub most_waste: usize,
    pub waste_rate: usize,
    pub scores: ScoreConfig,
}

/// What peers' scores are made of, besides those of the topics.
#[derive(Clone, Copy)]
pub struct ScoreConfig {
    /// Below these scores, a peer gets no gossip, nothing that this side publishes, and no
    /// attention at all.
    pub gossip_threshold: f64,
    pub publish_threshold: f64,
    pub graylist_threshold: f64,
    /// A mesh whose median is below this score gets new peers.
    pub opportunistic_graft_threshold: f64,
    /// The most that topics can add to a score, or 0 for no limit.
    pub topic_cap: f64,
    /// The weight of the score that the application gives.
    pub application_weight: f64,
    /// More peers than this on one IP address cost the square of the surplus.
    pub colocation_threshold: f64,
    pub colocation_weight: f64,
    /// Broken rules beyond this number cost the square of the surplus.
    pub behaviour_threshold: f64,
    pub behaviour_weight: f64,
    pub behaviour_decay: f64,
    /// How often the counters shrink, and below what they are zero.
    pub decay_interval: u64,
    pub decay_to_zero: f64,
    /// How long the score of a peer is kept that has gone.
    pub retain: u64,
}

/// What the peers in a topic are rated by.
#[derive(Clone, Copy)]
pub struct TopicConfig {
    pub weight: f64,
    /// Whether messages are waited for, so that slow peers of the mesh are swapped.
    pub is_timed: bool,
    /// Whether the network stands still without its messages. The others can't take all of
    /// the room for messages that wait for a verdict.
    pub is_vital: bool,
    /// For the time in the mesh, in units of `mesh_quantum`.
    pub mesh_weight: f64,
    pub mesh_quantum: u64,
    pub mesh_cap: f64,
    /// For messages that came first from the peer.
    pub first_weight: f64,
    pub first_decay: f64,
    pub first_cap: f64,
    /// For fewer messages in the mesh than the threshold, once `delivery_activation` has
    /// passed. A copy counts if it comes within `delivery_window` of the first.
    pub delivery_weight: f64,
    pub delivery_decay: f64,
    pub delivery_cap: f64,
    pub delivery_threshold: f64,
    pub delivery_window: u64,
    pub delivery_activation: u64,
    /// For having been taken out of the mesh with too few messages.
    pub failure_weight: f64,
    pub failure_decay: f64,
    /// For messages that were rejected.
    pub invalid_weight: f64,
    pub invalid_decay: f64,
}

/// The time of a slot and of an epoch, which differ between networks.
#[derive(Clone, Copy)]
pub struct Clock {
    pub slot: u64,
    pub slots_per_epoch: u64,
}

/// The most that all topics of the beacon chain can add up to, as Lighthouse and Teku count
/// it: 10 for the time in the mesh and 40 for first messages, times the sum of the
/// weights: 0.5 each for blocks and aggregates, 1 for all attestations, and 0.05 each for
/// the three rare operations.
const MOST: f64 = 107.5;

/// By which factor a counter has to shrink at each of `ticks` ticks, so that it goes from 1
/// to `rest` in all.
pub fn decay(rest: f64, ticks: f64) -> f64 {
    // It is `rest` to the power of `1 / ticks`. This looks for the number between 0 and 1
    // whose power is `rest`, by halves.
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..60 {
        let middle = (low + high) / 2.0;
        if power(middle, ticks) < rest {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

/// A power whose exponent is rounded down.
fn power(base: f64, exponent: f64) -> f64 {
    let mut result = 1.0;
    let mut square = base;
    let mut left = exponent as u32;
    for _ in 0..32 {
        if left & 1 == 1 {
            result *= square;
        }
        square *= square;
        left >>= 1;
    }
    result
}

/// Where a counter ends that grows by `rate` at each tick, and then shrinks.
fn limit(decay: f64, rate: f64) -> f64 {
    rate / (1.0 - decay)
}

impl Clock {
    /// Mainnet's clock.
    pub fn mainnet() -> Clock {
        Clock {
            slot: 12_000,
            slots_per_epoch: 32,
        }
    }

    fn epoch(&self) -> u64 {
        self.slot.saturating_mul(self.slots_per_epoch)
    }
}

impl ScoreConfig {
    /// The thresholds that all consensus clients share, with the weights of Lighthouse,
    /// which counts down once per slot.
    pub fn ethereum(clock: &Clock) -> ScoreConfig {
        let slots = clock.slots_per_epoch as f64;
        let behaviour_decay = decay(0.01, 10.0 * slots);
        let surplus = limit(behaviour_decay, 10.0 / slots) - 6.0;
        ScoreConfig {
            gossip_threshold: -4000.0,
            publish_threshold: -8000.0,
            graylist_threshold: -16000.0,
            opportunistic_graft_threshold: 5.0,
            topic_cap: MOST / 2.0,
            application_weight: 1.0,
            colocation_threshold: 8.0,
            colocation_weight: -MOST / 2.0,
            behaviour_threshold: 6.0,
            behaviour_weight: -4000.0 / (surplus * surplus),
            behaviour_decay,
            decay_interval: clock.slot,
            decay_to_zero: 0.01,
            retain: clock.epoch().saturating_mul(100),
        }
    }
}

impl TopicConfig {
    /// The numbers for a topic of the beacon chain with this weight, on which so many
    /// messages are expected in a slot, and whose first messages count for so many epochs.
    /// Peers that deliver few messages aren't punished.
    pub fn ethereum(clock: &Clock, weight: f64, rate: f64, epochs: f64) -> TopicConfig {
        let slots = clock.slots_per_epoch as f64;
        let mesh_cap = 3_600_000.0 / clock.slot as f64;
        let first_decay = decay(0.01, epochs * slots);
        let first_cap = limit(first_decay, 2.0 * rate / 8.0);
        TopicConfig {
            weight,
            is_timed: false,
            is_vital: false,
            mesh_weight: 10.0 / mesh_cap,
            mesh_quantum: clock.slot,
            mesh_cap,
            first_weight: 40.0 / first_cap,
            first_decay,
            first_cap,
            delivery_weight: 0.0,
            delivery_decay: 0.0,
            delivery_cap: 0.0,
            delivery_threshold: 0.0,
            delivery_window: 2000,
            delivery_activation: 0,
            failure_weight: 0.0,
            failure_decay: 0.0,
            invalid_weight: -MOST / weight,
            invalid_decay: decay(0.01, 50.0 * slots),
        }
    }

    /// The numbers for blocks, of which there is one in each slot.
    pub fn beacon_block(clock: &Clock) -> TopicConfig {
        TopicConfig::ethereum(clock, 0.5, 1.0, 20.0).timed().vital()
    }

    /// The same numbers for a topic whose messages are waited for.
    pub fn timed(self) -> TopicConfig {
        let mut config = self;
        config.is_timed = true;
        config
    }

    /// The same numbers for a topic without whose messages the network stands still.
    pub fn vital(self) -> TopicConfig {
        let mut config = self;
        config.is_vital = true;
        config
    }

    /// A topic that has no influence on scores.
    pub fn neutral() -> TopicConfig {
        TopicConfig {
            weight: 0.0,
            is_timed: false,
            is_vital: false,
            mesh_weight: 0.0,
            mesh_quantum: 1000,
            mesh_cap: 0.0,
            first_weight: 0.0,
            first_decay: 0.0,
            first_cap: 0.0,
            delivery_weight: 0.0,
            delivery_decay: 0.0,
            delivery_cap: 0.0,
            delivery_threshold: 0.0,
            delivery_window: 0,
            delivery_activation: 0,
            failure_weight: 0.0,
            failure_decay: 0.0,
            invalid_weight: 0.0,
            invalid_decay: 0.0,
        }
    }
}

impl Config {
    /// The numbers of Ethereum's consensus specification, and those of gossipsub v1.1 for
    /// the rest.
    pub fn ethereum(clock: &Clock) -> Config {
        Config {
            degree: 8,
            degree_low: 6,
            degree_high: 12,
            degree_score: 4,
            degree_out: 2,
            degree_lazy: 6,
            gossip_factor: 0.25,
            history_length: 6,
            history_gossip: 3,
            seen_ttl: clock.epoch().saturating_mul(2),
            fanout_ttl: 60_000,
            prune_backoff: 60_000,
            unsubscribe_backoff: 10_000,
            backoff_slack: 700,
            graft_flood: 10_000,
            most_ihave_messages: 10,
            most_ihave_ids: 5000,
            retransmissions: 3,
            iwant_followup: 3000,
            opportunistic_ticks: 60,
            opportunistic_peers: 2,
            // About a minute, as long as a peer stays away that was pruned.
            swap_ticks: 86,
            swap_gap: 40.0,
            idontwant_size: 1000,
            flood_publish: false,
            // `MAX_PAYLOAD_SIZE` of 10 MiB, as snappy may make it larger, and 1024 more.
            largest_rpc: 12_234_442,
            most_topics: 1024,
            most_pending: 4096,
            most_pending_bytes: 256 << 20,
            // A slot of which this side can use nothing has 82 MB, with 128 columns and the
            // votes of a million validators.
            most_waste: 128 << 20,
            waste_rate: 32 << 20,
            scores: ScoreConfig::ethereum(clock),
        }
    }
}
