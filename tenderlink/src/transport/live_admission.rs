//! Fair delivery after bounded ingress; this does not establish STP ingress fairness.
use super::*;
use admission_plan::{AdmissionPlan, Class, Offer, Policy, Session};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct FairInbox {
    plan: AdmissionPlan,
    sessions: BTreeMap<Vec<u8>, Session>,
    next: u64,
    policy: Policy,
}
impl FairInbox {
    pub(super) fn new(policy: Policy) -> Self {
        Self {
            plan: AdmissionPlan::new(policy).expect("validated policy"),
            sessions: BTreeMap::new(),
            next: 0,
            policy,
        }
    }
    pub(super) fn take(
        &mut self,
        peers: &HashMap<ConnectionKey, PeerState>,
        inbox: &mut SessionMessages,
        stats: &mut TransportStats,
    ) -> SessionMessages {
        // Full key authentication is conditional on STP's established handshake.
        // Multiple still-current sessions share one full identity and FIFO head.
        let mut current = BTreeMap::new();
        for state in peers
            .values()
            .filter(|s| s.is_connected() && s.address.key.len() == 32)
        {
            let class = if state.tier > PeerTier::Other {
                Class::Consensus
            } else {
                Class::Ordinary
            };
            current
                .entry(state.address.key.clone())
                .and_modify(|c| {
                    if class == Class::Consensus {
                        *c = class;
                    }
                })
                .or_insert(class);
        }
        let mut headed = BTreeSet::new();
        for (peer, hash, _) in inbox.iter() {
            if let Some(state) = peers.get(peer).filter(|s| {
                s.is_connected() && s.handshake_hash == *hash && s.address.key.len() == 32
            }) {
                if headed.insert(state.address.key.clone()) {
                    current.insert(
                        state.address.key.clone(),
                        if state.tier > PeerTier::Other {
                            Class::Consensus
                        } else {
                            Class::Ordinary
                        },
                    );
                }
            }
        }
        self.sessions.retain(|key, _| current.contains_key(key));
        let mut roster = Vec::new();
        for (key, class) in current {
            let session = *self.sessions.entry(key).or_insert_with(|| {
                let identity = self.next;
                self.next = self
                    .next
                    .checked_add(1)
                    .expect("admission identity space exhausted");
                Session {
                    identity,
                    generation: 0,
                }
            });
            roster.push((session, class));
        }
        self.plan
            .authenticated_roster(&roster)
            .expect("deduplicated full identities");
        let session_for = |peer: &ConnectionKey, hash: &[u8; 64]| {
            let state = peers.get(peer)?;
            if !state.is_connected() || state.handshake_hash != *hash {
                return None;
            }
            self.sessions.get(&state.address.key).copied()
        };
        // Index each identity's FIFO once. Additional borrowing passes do not
        // repeatedly scan or move an inbox full of one identity's messages.
        let mut queues: BTreeMap<Session, VecDeque<usize>> = BTreeMap::new();
        for (index, (peer, hash, _)) in inbox.iter().enumerate() {
            if let Some(session) = session_for(peer, hash) {
                queues.entry(session).or_default().push_back(index);
            }
        }
        let mut chosen = BTreeSet::new();
        let mut remaining = self.policy.global;
        let mut first = true;
        loop {
            let offers: Vec<_> = queues
                .iter()
                .filter_map(|(&session, queue)| {
                    queue.front().map(|&index| Offer {
                        session,
                        bytes: inbox[index].2.len(),
                    })
                })
                .collect();
            // A second current session with this identity cannot inherit a
            // finalizer role proved only on a different handshake.
            for (session, class) in &mut roster {
                if let Some(index) = queues.get(session).and_then(|q| q.front()) {
                    let state = &peers[&inbox[*index].0];
                    *class = if state.tier > PeerTier::Other {
                        Class::Consensus
                    } else {
                        Class::Ordinary
                    };
                }
            }
            self.plan
                .authenticated_roster(&roster)
                .expect("unique full identities");
            let selected = if first {
                self.plan.window(&offers)
            } else {
                self.plan.borrowed_window(&offers, remaining)
            }
            .expect("current unique heads");
            first = false;
            if selected.is_empty() {
                break;
            }
            for offer in selected {
                let index = queues
                    .get_mut(&offer.session)
                    .expect("offered queue")
                    .pop_front()
                    .expect("offered head");
                chosen.insert(index);
                remaining.count -= 1;
                remaining.bytes -= offer.bytes;
            }
            if remaining.count == 0 || remaining.bytes == 0 {
                break;
            }
        }
        let mut delivered = SessionMessages::new();
        let mut retained = SessionMessages::new();
        for (index, record) in std::mem::take(inbox).into_iter().enumerate() {
            if chosen.contains(&index) {
                delivered.push_back(record);
            } else if session_for(&record.0, &record.1).is_some() {
                retained.push_back(record);
            } else {
                stats.inbox_dropped_messages += 1;
                stats.inbox_dropped_bytes += record.2.len() as u64;
            }
        }
        *inbox = retained;
        delivered
    }
}

/// Answers what one dispatch asks about an inbox, for each record the inbox has no room for, in a
/// few passes over it in all. The first questions are answered by reading it, which for one record
/// is the cheapest. Once they have read as much as one pass does, the counts are made, and are kept
/// up to date until the dispatch ends. No session changes during a dispatch.
#[derive(Default)]
pub(super) struct InboxIndex<'a> {
    counts: Option<InboxCounts<'a>>,
    read: usize,
}
impl<'a> InboxIndex<'a> {
    fn counts(
        &mut self,
        peers: &'a HashMap<ConnectionKey, PeerState>,
        inbox: &SessionMessages,
    ) -> &mut InboxCounts<'a> {
        self.counts
            .get_or_insert_with(|| InboxCounts::new(peers, inbox))
    }
    /// Whether the inbox holds a record of the full identity `key`.
    fn represents(
        &mut self,
        peers: &'a HashMap<ConnectionKey, PeerState>,
        inbox: &SessionMessages,
        key: &[u8],
    ) -> bool {
        if self.counts.is_none() && self.read < inbox.len() {
            return inbox.iter().any(|(peer, hash, _)| {
                #[cfg(test)]
                tests::count_read();
                self.read += 1;
                authenticated(peers, *peer, *hash).is_some_and(|s| s.address.key == key)
            });
        }
        self.counts(peers, inbox).held.contains_key(key)
    }
    /// The record is now the inbox's last.
    pub(super) fn pushed(
        &mut self,
        peers: &'a HashMap<ConnectionKey, PeerState>,
        peer: ConnectionKey,
        hash: [u8; 64],
        bytes: usize,
    ) {
        if let Some(counts) = &mut self.counts {
            counts.pushed(peers, peer, hash, bytes);
        }
    }
}
/// What an inbox holds of each authenticated full identity.
struct InboxCounts<'a> {
    /// The records of each identity: one it lists is represented.
    held: HashMap<&'a [u8], usize>,
    /// Records and bytes, by class.
    totals: [(usize, usize); 2],
    /// By class, no record behind its identity's first is smaller than this.
    least_excess: [usize; 2],
    /// The class and bytes of each record a search has found too little to recall for since the
    /// inbox last changed. A search depends on nothing else, so another for such a record would end
    /// the same.
    no_room: BTreeSet<(usize, usize)>,
}
impl<'a> InboxCounts<'a> {
    fn new(peers: &'a HashMap<ConnectionKey, PeerState>, inbox: &SessionMessages) -> Self {
        let mut counts = Self {
            held: HashMap::new(),
            totals: [(0, 0); 2],
            least_excess: [usize::MAX; 2],
            no_room: BTreeSet::new(),
        };
        for (peer, hash, message) in inbox {
            #[cfg(test)]
            tests::count_read();
            counts.pushed(peers, *peer, *hash, message.len());
        }
        counts
    }
    fn pushed(
        &mut self,
        peers: &'a HashMap<ConnectionKey, PeerState>,
        peer: ConnectionKey,
        hash: [u8; 64],
        bytes: usize,
    ) {
        self.no_room.clear();
        let Some(state) = authenticated(peers, peer, hash) else {
            return;
        };
        let class = ingress_class(state);
        let held = self.held.entry(&state.address.key).or_default();
        if *held > 0 {
            self.least_excess[class] = self.least_excess[class].min(bytes);
        }
        *held += 1;
        self.totals[class].0 += 1;
        self.totals[class].1 += bytes;
    }
    /// A record behind its identity's first has left the inbox.
    fn reclaimed(&mut self, state: &PeerState, bytes: usize) {
        self.no_room.clear();
        *self
            .held
            .get_mut(&state.address.key[..])
            .expect("indexed identity") -= 1;
        let total = &mut self.totals[ingress_class(state)];
        total.0 -= 1;
        total.1 -= bytes;
    }
}

/// Make room only by reclaiming a non-head record of an already represented
/// full identity. Never evict a retained authenticated identity's first offer.
pub(super) fn reclaim_excess<'a>(
    peers: &'a HashMap<ConnectionKey, PeerState>,
    to: &mut ConsumerState,
    index: &mut InboxIndex<'a>,
    incoming: (ConnectionKey, [u8; 64], usize),
    policy: Policy,
    limits: &TransportLimits,
    stats: &mut TransportStats,
) {
    let (peer, hash, bytes) = incoming;
    let Some(state) = authenticated(peers, peer, hash) else {
        return;
    };
    if !to.attached
        || bytes > limits.consumer_inbox_peer_bytes
        || bytes > limits.consumer_inbox_bytes
        || limits.consumer_inbox_peer_messages == 0
        || limits.consumer_inbox_messages == 0
    {
        return;
    }
    let (peer_count, peer_bytes) = to.inbox_by_peer.get(&peer).copied().unwrap_or_default();
    if peer_count >= limits.consumer_inbox_peer_messages
        || peer_bytes
            .checked_add(bytes)
            .is_none_or(|n| n > limits.consumer_inbox_peer_bytes)
    {
        return;
    }
    if to.inbox.len() < limits.consumer_inbox_messages
        && to.inbox_bytes.saturating_add(bytes) <= limits.consumer_inbox_bytes
    {
        return;
    }
    if index.represents(peers, &to.inbox, &state.address.key) {
        return;
    }
    let counted = index.counts(peers, &to.inbox);
    let incoming_class = ingress_class(state);
    if counted.no_room.contains(&(incoming_class, bytes)) {
        return;
    }
    let mut totals = counted.totals;
    let floors = [0, 1].map(|c: usize| {
        (
            totals[c].0.min(policy.reserved[c].count),
            totals[c].1.min(policy.reserved[c].bytes),
        )
    });
    // Whether its class keeps its floor without a record of this size, the incoming one in.
    let recallable = |totals: &[(usize, usize); 2], c: usize, old_bytes: usize| {
        let same = c == incoming_class;
        totals[c].0 + usize::from(same) > floors[c].0
            && (totals[c].1 + if same { bytes } else { 0 })
                .checked_sub(old_bytes)
                .is_some_and(|projected| projected >= floors[c].1)
    };
    // The search below finds nothing if not even the smallest record there may be is recallable.
    if ![0, 1]
        .into_iter()
        .any(|c| recallable(&totals, c, counted.least_excess[c]))
    {
        return;
    }
    let mut removed_bytes = 0;
    let mut victims = Vec::new();
    let mut behind = HashMap::new();
    let mut least_excess = [usize::MAX; 2];
    for (i, (key, hash, message)) in to.inbox.iter().enumerate().rev() {
        #[cfg(test)]
        tests::count_read();
        let Some(s) = authenticated(peers, *key, *hash) else {
            continue;
        };
        let behind = behind.entry(&s.address.key[..]).or_insert(0usize);
        *behind += 1;
        if *behind == counted.held[&s.address.key[..]] {
            continue; // its identity's first
        }
        let c = ingress_class(s);
        let old_bytes = message.len();
        least_excess[c] = least_excess[c].min(old_bytes);
        if !recallable(&totals, c, old_bytes) {
            continue;
        }
        totals[c].0 -= 1;
        totals[c].1 -= old_bytes;
        removed_bytes += old_bytes;
        victims.push(i);
        if to.inbox.len() - victims.len() < limits.consumer_inbox_messages
            && to.inbox_bytes - removed_bytes + bytes <= limits.consumer_inbox_bytes
        {
            break;
        }
    }
    if victims.is_empty() {
        counted.least_excess = least_excess;
    }
    // Commit only if the incoming whole record fits after all selected recalls.
    if to.inbox.len() - victims.len() >= limits.consumer_inbox_messages
        || to.inbox_bytes - removed_bytes + bytes > limits.consumer_inbox_bytes
    {
        counted.no_room.insert((incoming_class, bytes));
        return;
    }
    if to.ingress_claims.as_ref().is_some_and(|claims| {
        !claims.allows(
            peers,
            incoming,
            to.inbox.len() - victims.len(),
            to.inbox_bytes - removed_bytes,
            limits,
        )
    }) {
        return;
    }
    for i in victims {
        let (key, _, message) = to.inbox.remove(i).expect("candidate exists");
        to.inbox_bytes -= message.len();
        counted.reclaimed(&peers[&key], message.len());
        if let Some(counts) = to.inbox_by_peer.get_mut(&key) {
            counts.0 -= 1;
            counts.1 -= message.len();
            if counts.0 == 0 {
                to.inbox_by_peer.remove(&key);
            }
        }
        stats.inbox_dropped_messages += 1;
        stats.inbox_dropped_bytes += message.len() as u64;
    }
}

/// Recurring ingress reservations after a consumer service releases capacity.
/// Waiters store no payload and are bounded by exact current STP sessions. A
/// claim lasts one consumer-service interval; a silent claimant is then removed.
/// Fairness requires recurring consumer service, positive compatible class
/// budgets, released fitting capacity and a fitting reoffer in a granted interval.
/// It provides no guarantee before STP supplies those reoffers.
pub(super) struct IngressClaims {
    policy: Policy,
    waiting: BTreeMap<Vec<u8>, Waiting>,
    order: [VecDeque<Vec<u8>>; 2],
    claims: Vec<(Vec<u8>, Waiting)>,
    first: usize,
}
#[derive(Clone)]
struct Waiting {
    peer: ConnectionKey,
    hash: [u8; 64],
    bytes: usize,
    class: usize,
    reoffered: bool,
}
fn authenticated(
    peers: &HashMap<ConnectionKey, PeerState>,
    peer: ConnectionKey,
    hash: [u8; 64],
) -> Option<&PeerState> {
    peers
        .get(&peer)
        .filter(|s| s.is_connected() && s.handshake_hash == hash && s.address.key.len() == 32)
}
fn ingress_class(state: &PeerState) -> usize {
    usize::from(state.tier == PeerTier::Other)
}
impl IngressClaims {
    pub(super) fn new(policy: Policy) -> Self {
        Self {
            policy,
            waiting: BTreeMap::new(),
            order: Default::default(),
            claims: Vec::new(),
            first: 0,
        }
    }
    fn forget(&mut self, key: &[u8]) {
        self.waiting.remove(key);
        self.claims.retain(|(k, _)| k != key);
        for order in &mut self.order {
            order.retain(|k| k != key);
        }
    }
    pub(super) fn prune(
        &mut self,
        peers: &HashMap<ConnectionKey, PeerState>,
        inbox: &SessionMessages,
    ) {
        if self.waiting.is_empty() {
            self.claims.clear();
            return;
        }
        let represented: BTreeSet<_> = inbox
            .iter()
            .filter_map(|(peer, hash, _)| {
                authenticated(peers, *peer, *hash).map(|s| &s.address.key)
            })
            .collect();
        self.waiting.retain(|key, offer| {
            !represented.contains(key)
                && authenticated(peers, offer.peer, offer.hash)
                    .is_some_and(|s| s.address.key == *key && ingress_class(s) == offer.class)
        });
        self.claims.retain(|(key, offer)| {
            self.waiting.contains_key(key)
                && authenticated(peers, offer.peer, offer.hash)
                    .is_some_and(|s| s.address.key == *key && ingress_class(s) == offer.class)
        });
        for (class, order) in self.order.iter_mut().enumerate() {
            order.retain(|key| self.waiting.get(key).is_some_and(|w| w.class == class));
        }
    }
    pub(super) fn allows(
        &self,
        peers: &HashMap<ConnectionKey, PeerState>,
        incoming: (ConnectionKey, [u8; 64], usize),
        queued: usize,
        queued_bytes: usize,
        limits: &TransportLimits,
    ) -> bool {
        let (peer, hash, bytes) = incoming;
        let state = authenticated(peers, peer, hash);
        let matching = |offer: &Waiting| {
            state.is_some_and(|s| {
                offer.peer == peer
                    && offer.hash == hash
                    && offer.class == ingress_class(s)
                    && bytes <= offer.bytes
            })
        };
        let (reserved_count, reserved_bytes) = self
            .claims
            .iter()
            .filter(|(_, offer)| !matching(offer))
            .fold((0usize, 0usize), |(count, total), (_, offer)| {
                (count + 1, total.saturating_add(offer.bytes))
            });
        queued.saturating_add(1).saturating_add(reserved_count) <= limits.consumer_inbox_messages
            && queued_bytes
                .saturating_add(bytes)
                .saturating_add(reserved_bytes)
                <= limits.consumer_inbox_bytes
    }
    pub(super) fn refused<'a>(
        &mut self,
        peers: &'a HashMap<ConnectionKey, PeerState>,
        inbox: &SessionMessages,
        index: &mut InboxIndex<'a>,
        incoming: (ConnectionKey, [u8; 64], usize),
        limits: &TransportLimits,
    ) {
        let (peer, hash, bytes) = incoming;
        let Some(state) = authenticated(peers, peer, hash) else {
            return;
        };
        if bytes == 0
            || bytes > self.policy.global.bytes
            || bytes > limits.consumer_inbox_bytes
            || bytes > limits.consumer_inbox_peer_bytes
            || self.policy.global.count == 0
            || limits.consumer_inbox_messages == 0
            || limits.consumer_inbox_peer_messages == 0
        {
            return;
        }
        let key = &state.address.key;
        if index.represents(peers, inbox, key) {
            return;
        }
        let class = ingress_class(state);
        let active = self.claims.iter().any(|(k, _)| k == key);
        if let Some(waiter) = self.waiting.get_mut(key) {
            if active && !waiter.reoffered {
                // A too-small claim must not erase a newer larger whole head.
                // Retain its first new refusal for the next fitting grant.
                let old_class = waiter.class;
                *waiter = Waiting {
                    peer,
                    hash,
                    bytes,
                    class,
                    reoffered: true,
                };
                if old_class != class {
                    self.order[old_class].retain(|k| k != key);
                    self.order[class].push_back(key.clone());
                }
            }
            return;
        }
        self.waiting.insert(
            key.clone(),
            Waiting {
                peer,
                hash,
                bytes,
                class,
                reoffered: false,
            },
        );
        self.order[class].push_back(key.clone());
    }
    pub(super) fn accepted(
        &mut self,
        peers: &HashMap<ConnectionKey, PeerState>,
        peer: ConnectionKey,
        hash: [u8; 64],
    ) {
        if let Some(state) = authenticated(peers, peer, hash) {
            self.forget(&state.address.key);
        }
    }
    pub(super) fn boundary(
        &mut self,
        peers: &HashMap<ConnectionKey, PeerState>,
        inbox: &SessionMessages,
        limits: &TransportLimits,
    ) {
        self.prune(peers, inbox);
        for (key, _) in std::mem::take(&mut self.claims) {
            if self.waiting.get(&key).is_some_and(|w| w.reoffered) {
                self.waiting
                    .get_mut(&key)
                    .expect("retained reoffer")
                    .reoffered = false;
            } else {
                self.forget(&key);
            }
        }
        let mut remaining = admission_plan::Limit {
            count: limits
                .consumer_inbox_messages
                .saturating_sub(inbox.len())
                .min(self.policy.global.count),
            bytes: limits
                .consumer_inbox_bytes
                .saturating_sub(inbox.iter().map(|r| r.2.len()).sum())
                .min(self.policy.global.bytes),
        };
        let classes = [self.first, 1 - self.first];
        self.first = 1 - self.first;
        for class in classes {
            let mut budget = self.policy.reserved[class];
            self.grant(class, &mut budget, &mut remaining);
        }
        for class in classes {
            let mut budget = remaining;
            self.grant(class, &mut budget, &mut remaining);
        }
    }
    fn grant(
        &mut self,
        class: usize,
        budget: &mut admission_plan::Limit,
        remaining: &mut admission_plan::Limit,
    ) {
        let mut selected = Vec::new();
        for key in &self.order[class] {
            if self.claims.iter().any(|(k, _)| k == key) {
                continue;
            }
            let offer = &self.waiting[key];
            if budget.count == 0
                || remaining.count == 0
                || offer.bytes > budget.bytes
                || offer.bytes > remaining.bytes
            {
                continue;
            }
            budget.count -= 1;
            budget.bytes -= offer.bytes;
            remaining.count -= 1;
            remaining.bytes -= offer.bytes;
            self.claims.push((key.clone(), offer.clone()));
            selected.push(key.clone());
        }
        self.order[class].retain(|key| !selected.contains(key));
        self.order[class].extend(selected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use admission_plan::Limit;
    use shielded_transport_pigeon::stp::{
        CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, new_keypair_from_connect_magic1,
    };
    use std::net::Ipv6Addr;
    fn peer(tier: PeerTier, port: u16) -> (ConnectionKey, PeerState) {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
        (
            address.connection_key(),
            PeerState {
                address,
                handshake_hash: [port as u8; 64],
                connected_at: Instant::now(),
                admitted_at: Instant::now(),
                outboxes: Default::default(),
                closing: false,
                inbound: true,
                tier,
                reconnecting: false,
            },
        )
    }
    fn policy() -> Policy {
        Policy {
            global: Limit { count: 2, bytes: 6 },
            reserved: [Limit { count: 1, bytes: 3 }; 2],
        }
    }
    #[test]
    fn retained_heads_protect_both_classes_and_borrow_slack() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let mut inbox = VecDeque::from([
            (a, [1; 64], vec![0x80; 3]),
            (a, [1; 64], vec![0x80; 3]),
            (b, [2; 64], vec![0x80; 3]),
        ]);
        let mut fair = FairInbox::new(policy());
        let mut stats = TransportStats::default();
        let first = fair.take(&peers, &mut inbox, &mut stats);
        assert_eq!(first.len(), 2);
        assert!(
            first.iter().any(|r| r.0 == b),
            "FIFO negative control would serve only a"
        );
        assert_eq!(inbox.len(), 1);
        assert_eq!(fair.take(&peers, &mut inbox, &mut stats).len(), 1);
        assert!(inbox.is_empty());
    }
    #[test]
    fn current_handshake_full_key_and_connected_state_are_required() {
        let (a, mut pa) = peer(PeerTier::CurrentRoster, 1);
        let mut fair = FairInbox::new(policy());
        for (hash, reconnecting, closing, short_key) in [
            ([2; 64], false, false, false),
            ([1; 64], true, false, false),
            ([1; 64], false, true, false),
            ([1; 64], false, false, true),
        ] {
            pa.reconnecting = reconnecting;
            pa.closing = closing;
            if short_key {
                pa.address.key.truncate(2);
            }
            let mut inbox = VecDeque::from([(a, hash, vec![0x80; 3])]);
            let mut stats = TransportStats::default();
            let peers = HashMap::from([(a, pa)]);
            assert!(fair.take(&peers, &mut inbox, &mut stats).is_empty());
            assert!(inbox.is_empty());
            assert_eq!(stats.inbox_dropped_messages, 1);
            pa = peers.into_values().next().unwrap();
        }
    }
    #[test]
    fn full_identity_is_not_counted_twice_across_sessions() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, mut pb) = peer(PeerTier::Other, 2);
        pb.address.key = pa.address.key.clone();
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let mut inbox = VecDeque::from([(a, [1; 64], vec![0x80; 3]), (b, [2; 64], vec![0x80; 3])]);
        let mut stats = TransportStats::default();
        let one = Policy {
            global: Limit { count: 1, bytes: 3 },
            reserved: [Limit { count: 1, bytes: 3 }, Limit { count: 0, bytes: 0 }],
        };
        let delivered = FairInbox::new(one).take(&peers, &mut inbox, &mut stats);
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].0, a);
        assert_eq!(stats.inbox_dropped_messages, 0);
        assert_eq!(inbox.len(), 1);
        assert_eq!(
            FairInbox::new(policy())
                .take(&peers, &mut inbox, &mut stats)
                .len(),
            1
        );
    }
    #[test]
    fn hub_opt_in_survives_later_attach_and_preserves_bounds_and_first_heads() {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let limits = TransportLimits {
            consumer_inbox_messages: 2,
            consumer_inbox_bytes: 6,
            ..Default::default()
        };
        let shared = SharedTransport::with_limits(
            vec![key],
            0,
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            limits,
        );
        assert!(lock(&shared.0).handle.admission_policy.is_none());
        shared.set_authenticated_admission(Some(policy())).unwrap();
        let mut consumer = shared.attach(Consumer::Bft);
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let (c, pc) = peer(PeerTier::Other, 3);
        let wanted = vec![
            (pa.address.clone(), pa.handshake_hash),
            (pb.address.clone(), pb.handshake_hash),
            (pc.address.clone(), pc.handshake_hash),
        ];
        {
            let mut hub = lock(&shared.0);
            hub.handle.peers.extend([(a, pa), (b, pb), (c, pc)]);
            hub.route(VecDeque::from([
                (a, [1; 64], vec![0x81; 3]),
                (a, [1; 64], vec![0x81; 3]),
            ]));
            hub.route(VecDeque::from([(b, [2; 64], vec![0x81; 3])]));
            let queue = &hub.consumers[Consumer::Bft as usize];
            assert_eq!(queue.inbox.len(), 2);
            assert_eq!(queue.inbox_bytes, 6);
            assert!(queue.inbox.iter().any(|r| r.0 == b));
            assert_eq!(queue.inbox_by_peer[&a], (1, 3));
            hub.route(VecDeque::from([(c, [3; 64], vec![0x81; 3])]));
            assert!(
                !hub.consumers[Consumer::Bft as usize]
                    .inbox
                    .iter()
                    .any(|r| r.0 == c),
                "all retained first heads must survive"
            );
        }
        let pull = consumer
            .service(NetworkThreadPush {
                wanted_connections: wanted,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(pull.received_unreliable_messages.len(), 2);
        assert!(
            lock(&shared.0).consumers[Consumer::Bft as usize]
                .inbox
                .is_empty()
        );
        let invalid = Policy {
            global: Limit { count: 3, bytes: 6 },
            ..policy()
        };
        assert_eq!(
            shared.set_authenticated_admission(Some(invalid)),
            Err(admission_plan::Error::IncompatibleMinima)
        );
        assert_eq!(lock(&shared.0).handle.admission_policy, Some(policy()));
        shared.set_authenticated_admission(None).unwrap();
        assert!(lock(&shared.0).handle.admission_policy.is_none());
    }

    #[test]
    fn additional_passes_share_slack_without_multiplying_global_limits() {
        let (a, pa) = peer(PeerTier::Other, 1);
        let peers = HashMap::from([(a, pa)]);
        let mut inbox = VecDeque::from([
            (a, [1; 64], vec![0x81; 3]),
            (a, [1; 64], vec![0x81; 3]),
            (a, [1; 64], vec![0x81; 3]),
        ]);
        let mut stats = TransportStats::default();
        let delivered = FairInbox::new(policy()).take(&peers, &mut inbox, &mut stats);
        assert_eq!(delivered.len(), 2);
        assert_eq!(inbox.len(), 1);
        assert_eq!(delivered.iter().map(|r| r.2.len()).sum::<usize>(), 6);
    }
    #[test]
    fn multi_record_recall_is_transactional_and_keeps_class_floor() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let limits = TransportLimits {
            consumer_inbox_messages: 4,
            consumer_inbox_bytes: 4,
            ..Default::default()
        };
        let base = Policy {
            global: Limit { count: 4, bytes: 4 },
            reserved: [Limit { count: 1, bytes: 1 }; 2],
        };
        for (reserved, expected) in [
            (Limit { count: 1, bytes: 1 }, 1),
            (Limit { count: 3, bytes: 3 }, 4),
        ] {
            let mut to = ConsumerState {
                attached: true,
                ..Default::default()
            };
            to.inbox = (0..4).map(|_| (a, [1; 64], vec![0x81])).collect();
            to.inbox_bytes = 4;
            to.inbox_by_peer.insert(a, (4, 4));
            let mut stats = TransportStats::default();
            let policy = Policy {
                reserved: [reserved, base.reserved[1]],
                ..base
            };
            reclaim_excess(
                &peers,
                &mut to,
                &mut InboxIndex::default(),
                (b, [2; 64], 3),
                policy,
                &limits,
                &mut stats,
            );
            assert_eq!(to.inbox.len(), expected);
            assert_eq!(to.inbox_bytes, expected);
            assert_eq!(to.inbox_by_peer[&a], (expected, expected));
            assert_eq!(stats.inbox_dropped_messages, (4 - expected) as u64);
        }
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn opt_in_one_message_windows_deliver_over_real_stp_loopback() {
        let node = || {
            let key =
                new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
                    .unwrap();
            let port = super::super::tests::free_port();
            let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
            let transport = SharedTransport::with_bind_ip(
                vec![key],
                port,
                None,
                (1_000_000, 512 * 1024, 32 << 20),
                TransportLimits::default(),
                std::net::IpAddr::V6(Ipv6Addr::LOCALHOST),
            );
            (transport, address)
        };
        let (sender, _) = node();
        let (receiver, address) = node();
        receiver
            .set_authenticated_admission(Some(Policy {
                global: Limit { count: 1, bytes: 3 },
                reserved: [Limit { count: 0, bytes: 0 }, Limit { count: 1, bytes: 3 }],
            }))
            .unwrap();
        let mut send = sender.attach(Consumer::Bft);
        let mut recv = receiver.attach(Consumer::Bft);
        let mut sending = Vec::new();
        let mut receiving = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while sending.is_empty() || receiving.is_empty() {
            let a = send
                .service(NetworkThreadPush {
                    initiate_connections: vec![address.clone()],
                    wanted_connections: sending,
                    ..Default::default()
                })
                .unwrap();
            sending = a.current_connections;
            let b = recv
                .service(NetworkThreadPush {
                    wanted_connections: receiving,
                    ..Default::default()
                })
                .unwrap();
            receiving = b.current_connections;
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let a = send
            .service(NetworkThreadPush {
                wanted_connections: sending.clone(),
                send_unreliable: (0..3)
                    .map(|i| (address.connection_key(), vec![0x81, i, 0]))
                    .collect(),
                ..Default::default()
            })
            .unwrap();
        sending = a.current_connections;
        let mut seen = BTreeSet::new();
        while seen.len() < 3 {
            sending = send
                .service(NetworkThreadPush {
                    wanted_connections: sending,
                    ..Default::default()
                })
                .unwrap()
                .current_connections;
            let b = recv
                .service(NetworkThreadPush {
                    wanted_connections: receiving,
                    ..Default::default()
                })
                .unwrap();
            receiving = b.current_connections;
            assert!(b.received_unreliable_messages.len() <= 1);
            for (_, message) in b.received_unreliable_messages {
                seen.insert(message[1]);
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(seen, BTreeSet::from([0, 1, 2]));
    }
    #[test]
    fn ordinary_head_cannot_inherit_another_sessions_finalizer_proof() {
        let (a, mut pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, mut pb) = peer(PeerTier::Other, 2);
        let (c, mut pc) = peer(PeerTier::CurrentRoster, 3);
        pa.address.key = vec![1; 32];
        pb.address.key = pa.address.key.clone();
        pc.address.key = vec![2; 32];
        let peers = HashMap::from([(a, pa), (b, pb), (c, pc)]);
        let one = Policy {
            global: Limit { count: 1, bytes: 3 },
            reserved: [Limit { count: 1, bytes: 3 }, Limit { count: 0, bytes: 0 }],
        };
        let mut fair = FairInbox::new(one);
        let mut inbox = VecDeque::from([
            (b, [2; 64], vec![0x81; 3]),
            (a, [1; 64], vec![0x81; 3]),
            (c, [3; 64], vec![0x81; 3]),
        ]);
        let result = fair.take(&peers, &mut inbox, &mut TransportStats::default());
        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0].0, c,
            "an identity-wide tier union would wrongly reserve b's unproved head"
        );
        assert_eq!(inbox.len(), 2);
    }

    #[test]
    fn peer_cap_rejection_never_recalls_other_peers_records() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let limits = TransportLimits {
            consumer_inbox_messages: 4,
            consumer_inbox_bytes: 4,
            consumer_inbox_peer_messages: 1,
            ..Default::default()
        };
        let mut to = ConsumerState {
            attached: true,
            ..Default::default()
        };
        to.inbox = VecDeque::from([
            (a, [1; 64], vec![0x81]),
            (a, [1; 64], vec![0x81]),
            (a, [1; 64], vec![0x81]),
            (b, [0; 64], vec![0x81]),
        ]);
        to.inbox_bytes = 4;
        to.inbox_by_peer.extend([(a, (3, 3)), (b, (1, 1))]);
        let mut stats = TransportStats::default();
        reclaim_excess(
            &peers,
            &mut to,
            &mut InboxIndex::default(),
            (b, [2; 64], 3),
            policy(),
            &limits,
            &mut stats,
        );
        assert_eq!(to.inbox.len(), 4);
        assert_eq!(stats.inbox_dropped_messages, 0);
    }
    fn recurring_hub(limits: TransportLimits, policy: Option<Policy>) -> Hub {
        let local =
            new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
                .unwrap();
        let (mut handle, _) = NetworkThreadHandle::new_unstarted(
            vec![local],
            0,
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            limits,
        );
        handle.admission_policy = policy;
        let mut hub = Hub {
            handle,
            consumers: Default::default(),
            redial: Default::default(),
            lock_times: Default::default(),
            dial_only: None,
        };
        hub.consumers[Consumer::Bft as usize].attached = true;
        hub
    }
    fn one_place() -> Policy {
        Policy {
            global: Limit { count: 1, bytes: 3 },
            reserved: [Limit { count: 0, bytes: 0 }, Limit { count: 1, bytes: 3 }],
        }
    }
    fn service_admission(hub: &mut Hub) -> Vec<ConnectionKey> {
        let wanted_connections = hub
            .handle
            .peers
            .values()
            .map(|s| (s.address.clone(), s.handshake_hash))
            .collect();
        hub.service_with_clock(
            Consumer::Bft,
            NetworkThreadPush {
                wanted_connections,
                ..Default::default()
            },
            Instant::now,
        )
        .received_unreliable_messages
        .into_iter()
        .map(|(key, _)| key)
        .collect()
    }
    fn assert_claim_bounds(hub: &Hub) {
        let to = &hub.consumers[Consumer::Bft as usize];
        let mut reserved = (0, 0);
        if let Some(claims) = &to.ingress_claims {
            reserved = (
                claims.claims.len(),
                claims.claims.iter().map(|(_, w)| w.bytes).sum::<usize>(),
            );
            assert!(claims.waiting.len() <= hub.handle.peers.len());
            assert_eq!(
                claims.order.iter().map(VecDeque::len).sum::<usize>(),
                claims.waiting.len()
            );
            assert_eq!(
                claims
                    .claims
                    .iter()
                    .map(|(key, _)| key)
                    .collect::<BTreeSet<_>>()
                    .len(),
                claims.claims.len()
            );
        }
        assert!(to.inbox.len() + reserved.0 <= hub.handle.limits.consumer_inbox_messages);
        assert!(to.inbox_bytes + reserved.1 <= hub.handle.limits.consumer_inbox_bytes);
        assert_eq!(
            to.inbox_bytes,
            to.inbox.iter().map(|r| r.2.len()).sum::<usize>()
        );
        let mut per_peer = HashMap::new();
        for (key, _, message) in &to.inbox {
            let count = per_peer.entry(*key).or_insert((0, 0));
            count.0 += 1;
            count.1 += message.len();
        }
        assert_eq!(per_peer, to.inbox_by_peer);
    }
    #[test]
    fn recurring_distinct_overload_rotates_claims_and_fifo_negative_control_starves() {
        for enabled in [false, true] {
            let limits = TransportLimits {
                consumer_inbox_messages: 1,
                consumer_inbox_bytes: 3,
                ..Default::default()
            };
            let mut hub = recurring_hub(limits, enabled.then_some(one_place()));
            let mut keys = Vec::new();
            for port in 1..=4 {
                let (key, state) = peer(PeerTier::Other, port);
                keys.push(key);
                hub.handle.peers.insert(key, state);
            }
            let mut last = HashMap::new();
            let mut served = HashMap::new();
            for window in 0..24 {
                for (index, key) in keys.iter().enumerate() {
                    hub.route(VecDeque::from([(
                        *key,
                        [(index + 1) as u8; 64],
                        vec![0x81; 3],
                    )]));
                    assert_claim_bounds(&hub);
                }
                let delivered = service_admission(&mut hub);
                assert_eq!(delivered.len(), 1);
                for key in delivered {
                    if let Some(previous) = last.insert(key, window) {
                        if enabled {
                            assert!(window - previous <= 4);
                        }
                    }
                    *served.entry(key).or_insert(0) += 1;
                }
                assert_claim_bounds(&hub);
            }
            if enabled {
                assert_eq!(served.len(), 4);
                assert!(keys.iter().all(|key| served[key] == 6));
            } else {
                assert_eq!(
                    served,
                    HashMap::from([(keys[0], 24)]),
                    "negative control must expose recurring ingress exclusion"
                );
            }
        }
    }
    #[test]
    fn silent_claim_expires_and_larger_reoffer_gets_a_fitting_claim() {
        let (key, state) = peer(PeerTier::Other, 1);
        let peers = HashMap::from([(key, state)]);
        let empty = SessionMessages::new();
        let limits = TransportLimits {
            consumer_inbox_messages: 1,
            consumer_inbox_bytes: 3,
            ..Default::default()
        };
        let mut claims = IngressClaims::new(one_place());
        claims.refused(
            &peers,
            &empty,
            &mut InboxIndex::default(),
            (key, [1; 64], 1),
            &limits,
        );
        claims.boundary(&peers, &empty, &limits);
        assert_eq!(claims.claims[0].1.bytes, 1);
        assert!(!claims.allows(&peers, (key, [1; 64], 3), 0, 0, &limits));
        claims.refused(
            &peers,
            &empty,
            &mut InboxIndex::default(),
            (key, [1; 64], 3),
            &limits,
        );
        claims.boundary(&peers, &empty, &limits);
        assert_eq!(claims.claims[0].1.bytes, 3);
        assert!(claims.allows(&peers, (key, [1; 64], 3), 0, 0, &limits));
        claims.boundary(&peers, &empty, &limits);
        assert!(claims.claims.is_empty());
        assert!(claims.waiting.is_empty());
        assert!(claims.allows(&peers, (key, [1; 64], 3), 0, 0, &limits));
    }
    #[test]
    fn scarce_capacity_alternates_classes_and_joint_capacity_preserves_both_floors() {
        let (c, pc) = peer(PeerTier::CurrentRoster, 1);
        let (o, po) = peer(PeerTier::Other, 2);
        let (sticky, ps) = peer(PeerTier::Other, 3);
        let peers = HashMap::from([(c, pc), (o, po), (sticky, ps)]);
        let limits = TransportLimits {
            consumer_inbox_messages: 2,
            consumer_inbox_bytes: 6,
            ..Default::default()
        };
        let mut claims = IngressClaims::new(policy());
        let held = VecDeque::from([(sticky, [3; 64], vec![0x81; 3])]);
        let mut classes = Vec::new();
        for _ in 0..8 {
            claims.refused(
                &peers,
                &held,
                &mut InboxIndex::default(),
                (c, [1; 64], 3),
                &limits,
            );
            claims.refused(
                &peers,
                &held,
                &mut InboxIndex::default(),
                (o, [2; 64], 3),
                &limits,
            );
            claims.boundary(&peers, &held, &limits);
            assert_eq!(claims.claims.len(), 1);
            classes.push(claims.claims[0].1.class);
            assert_eq!(held.len(), 1, "retained admitted heads are never recalled");
        }
        assert_eq!(classes, vec![0, 1, 0, 1, 0, 1, 0, 1]);
        let mut joint = IngressClaims::new(policy());
        joint.refused(
            &peers,
            &SessionMessages::new(),
            &mut InboxIndex::default(),
            (c, [1; 64], 3),
            &limits,
        );
        joint.refused(
            &peers,
            &SessionMessages::new(),
            &mut InboxIndex::default(),
            (o, [2; 64], 3),
            &limits,
        );
        joint.boundary(&peers, &SessionMessages::new(), &limits);
        assert_eq!(
            joint
                .claims
                .iter()
                .map(|(_, w)| w.class)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([0, 1])
        );
        assert_eq!(joint.claims.iter().map(|(_, w)| w.bytes).sum::<usize>(), 6);
    }
    #[test]
    fn failed_and_churned_claims_are_session_bound_and_metadata_stays_bounded() {
        let (a, pa) = peer(PeerTier::Other, 1);
        let (b, pb) = peer(PeerTier::CurrentRoster, 2);
        let mut peers = HashMap::from([(a, pa), (b, pb)]);
        let empty = SessionMessages::new();
        let limits = TransportLimits {
            consumer_inbox_messages: 1,
            consumer_inbox_bytes: 3,
            ..Default::default()
        };
        let mut claims = IngressClaims::new(Policy {
            reserved: [Limit { count: 0, bytes: 0 }; 2],
            ..one_place()
        });
        for generation in 1..=200u8 {
            peers.get_mut(&a).unwrap().handshake_hash = [generation; 64];
            claims.prune(&peers, &empty);
            claims.refused(
                &peers,
                &empty,
                &mut InboxIndex::default(),
                (a, [generation.wrapping_sub(1); 64], 3),
                &limits,
            );
            assert!(!claims.waiting.contains_key(&peers[&a].address.key));
            claims.refused(
                &peers,
                &empty,
                &mut InboxIndex::default(),
                (a, [generation; 64], 4),
                &limits,
            );
            assert!(
                !claims.waiting.contains_key(&peers[&a].address.key),
                "oversized offers must not acquire a claim"
            );
            claims.refused(
                &peers,
                &empty,
                &mut InboxIndex::default(),
                (a, [generation; 64], 3),
                &limits,
            );
            claims.refused(
                &peers,
                &empty,
                &mut InboxIndex::default(),
                (b, [2; 64], 3),
                &limits,
            );
            claims.boundary(&peers, &empty, &limits);
            assert!(claims.waiting.len() <= peers.len());
            assert!(claims.claims.len() <= 1);
            if let Some((_, offer)) = claims.claims.first() {
                assert!(authenticated(&peers, offer.peer, offer.hash).is_some());
            }
            // A claim whose matching source fails is immediately released on
            // the next dispatch's prune; a different session cannot redeem it.
            peers.get_mut(&a).unwrap().reconnecting = true;
            claims.prune(&peers, &empty);
            assert!(!claims.waiting.contains_key(&peers[&a].address.key));
            assert!(claims.claims.iter().all(|(_, w)| w.peer != a));
            peers.get_mut(&a).unwrap().reconnecting = false;
        }
    }
    #[test]
    fn unrelated_claim_prevents_transactional_excess_recall() {
        let (a, pa) = peer(PeerTier::Other, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let (c, pc) = peer(PeerTier::CurrentRoster, 3);
        let mut peers = HashMap::from([(a, pa), (b, pb), (c, pc)]);
        let limits = TransportLimits {
            consumer_inbox_messages: 3,
            consumer_inbox_bytes: 9,
            ..Default::default()
        };
        let policy = Policy {
            global: Limit { count: 3, bytes: 9 },
            ..policy()
        };
        let mut claims = IngressClaims::new(policy);
        claims.refused(
            &peers,
            &SessionMessages::new(),
            &mut InboxIndex::default(),
            (c, [3; 64], 3),
            &limits,
        );
        claims.boundary(&peers, &SessionMessages::new(), &limits);
        assert_eq!(claims.claims.len(), 1);
        let mut to = ConsumerState {
            attached: true,
            ingress_claims: Some(claims),
            ..Default::default()
        };
        to.inbox = VecDeque::from([(a, [1; 64], vec![0x81; 3]), (a, [1; 64], vec![0x81; 3])]);
        to.inbox_bytes = 6;
        to.inbox_by_peer.insert(a, (2, 6));
        let mut stats = TransportStats::default();
        reclaim_excess(
            &peers,
            &mut to,
            &mut InboxIndex::default(),
            (b, [2; 64], 6),
            policy,
            &limits,
            &mut stats,
        );
        assert_eq!(to.inbox.len(), 2);
        assert_eq!(to.inbox_bytes, 6);
        assert_eq!(to.inbox_by_peer[&a], (2, 6));
        assert_eq!(
            stats.inbox_dropped_messages, 0,
            "a later claim rejection must not recall an incumbent record"
        );
        peers.remove(&c);
        to.ingress_claims.as_mut().unwrap().prune(&peers, &to.inbox);
        reclaim_excess(
            &peers,
            &mut to,
            &mut InboxIndex::default(),
            (b, [2; 64], 6),
            policy,
            &limits,
            &mut stats,
        );
        assert_eq!(
            to.inbox.len(),
            1,
            "after the unrelated claim is retired the true excess is reclaimable"
        );
        assert_eq!(stats.inbox_dropped_messages, 1);
    }
    fn full_limits_hub(peers: u16) -> (Hub, Vec<ConnectionKey>) {
        let limits = TransportLimits::default();
        let half = Limit {
            count: limits.consumer_inbox_messages / 2,
            bytes: limits.consumer_inbox_bytes / 2,
        };
        let policy = Policy {
            global: Limit {
                count: limits.consumer_inbox_messages,
                bytes: limits.consumer_inbox_bytes,
            },
            reserved: [half; 2],
        };
        let mut hub = recurring_hub(limits, Some(policy));
        let keys = (1..=peers)
            .map(|port| {
                let (key, state) = peer(PeerTier::Other, port);
                hub.handle.peers.insert(key, state);
                key
            })
            .collect();
        (hub, keys)
    }
    fn sent(keys: &[ConnectionKey], from: usize, n: usize, bytes: usize) -> SessionMessages {
        (0..n)
            .map(|_| (keys[from], [from as u8 + 1; 64], vec![0x81; bytes]))
            .collect()
    }
    /// `reclaim_excess` as a scan of the whole inbox for every record: what it has to decide.
    fn reclaim_excess_by_scanning(
        peers: &HashMap<ConnectionKey, PeerState>,
        to: &mut ConsumerState,
        incoming: (ConnectionKey, [u8; 64], usize),
        policy: Policy,
        limits: &TransportLimits,
        stats: &mut TransportStats,
    ) {
        let (peer, hash, bytes) = incoming;
        let Some(state) = peers
            .get(&peer)
            .filter(|s| s.is_connected() && s.handshake_hash == hash && s.address.key.len() == 32)
        else {
            return;
        };
        if !to.attached
            || bytes > limits.consumer_inbox_peer_bytes
            || bytes > limits.consumer_inbox_bytes
            || limits.consumer_inbox_peer_messages == 0
            || limits.consumer_inbox_messages == 0
        {
            return;
        }
        let identity = |key: &ConnectionKey, hash: &[u8; 64]| {
            peers.get(key).filter(|s| {
                s.is_connected() && s.handshake_hash == *hash && s.address.key.len() == 32
            })
        };
        let (peer_count, peer_bytes) = to.inbox_by_peer.get(&peer).copied().unwrap_or_default();
        if peer_count >= limits.consumer_inbox_peer_messages
            || peer_bytes
                .checked_add(bytes)
                .is_none_or(|n| n > limits.consumer_inbox_peer_bytes)
        {
            return;
        }
        if to.inbox.len() < limits.consumer_inbox_messages
            && to.inbox_bytes.saturating_add(bytes) <= limits.consumer_inbox_bytes
        {
            return;
        }
        if to.inbox.iter().any(|(key, hash, _)| {
            identity(key, hash).is_some_and(|s| s.address.key == state.address.key)
        }) {
            return;
        }
        let class = |s: &PeerState| if s.tier > PeerTier::Other { 0 } else { 1 };
        let incoming_class = class(state);
        let mut seen = BTreeSet::new();
        let mut totals = [(0usize, 0usize); 2];
        let mut candidates = Vec::new();
        for (index, (key, hash, message)) in to.inbox.iter().enumerate() {
            if let Some(s) = identity(key, hash) {
                let c = class(s);
                totals[c].0 += 1;
                totals[c].1 += message.len();
                if !seen.insert(s.address.key.clone()) {
                    candidates.push((index, c));
                }
            }
        }
        let floors = [
            (
                totals[0].0.min(policy.reserved[0].count),
                totals[0].1.min(policy.reserved[0].bytes),
            ),
            (
                totals[1].0.min(policy.reserved[1].count),
                totals[1].1.min(policy.reserved[1].bytes),
            ),
        ];
        let mut removed_bytes = 0;
        let mut victims = Vec::new();
        for (index, c) in candidates.into_iter().rev() {
            let old_bytes = to.inbox[index].2.len();
            let same = c == incoming_class;
            let projected_count = totals[c].0 - 1 + usize::from(same);
            let projected_bytes = totals[c].1 - old_bytes + if same { bytes } else { 0 };
            if projected_count < floors[c].0 || projected_bytes < floors[c].1 {
                continue;
            }
            totals[c].0 -= 1;
            totals[c].1 -= old_bytes;
            removed_bytes += old_bytes;
            victims.push(index);
            if to.inbox.len() - victims.len() < limits.consumer_inbox_messages
                && to.inbox_bytes - removed_bytes + bytes <= limits.consumer_inbox_bytes
            {
                break;
            }
        }
        // Commit only if the incoming whole record fits after all selected recalls.
        if to.inbox.len() - victims.len() >= limits.consumer_inbox_messages
            || to.inbox_bytes - removed_bytes + bytes > limits.consumer_inbox_bytes
        {
            TOO_FEW.set(TOO_FEW.get() + usize::from(!victims.is_empty()));
            return;
        }
        if to.ingress_claims.as_ref().is_some_and(|claims| {
            !claims.allows(
                peers,
                incoming,
                to.inbox.len() - victims.len(),
                to.inbox_bytes - removed_bytes,
                limits,
            )
        }) {
            return;
        }
        for index in victims {
            let (key, _, message) = to.inbox.remove(index).expect("candidate exists");
            to.inbox_bytes -= message.len();
            if let Some(counts) = to.inbox_by_peer.get_mut(&key) {
                counts.0 -= 1;
                counts.1 -= message.len();
                if counts.0 == 0 {
                    to.inbox_by_peer.remove(&key);
                }
            }
            stats.inbox_dropped_messages += 1;
            stats.inbox_dropped_bytes += message.len() as u64;
        }
    }
    /// `IngressClaims::refused` in the same way.
    fn refused_by_scanning(
        this: &mut IngressClaims,
        peers: &HashMap<ConnectionKey, PeerState>,
        inbox: &SessionMessages,
        incoming: (ConnectionKey, [u8; 64], usize),
        limits: &TransportLimits,
    ) {
        let (peer, hash, bytes) = incoming;
        let Some(state) = authenticated(peers, peer, hash) else {
            return;
        };
        if bytes == 0
            || bytes > this.policy.global.bytes
            || bytes > limits.consumer_inbox_bytes
            || bytes > limits.consumer_inbox_peer_bytes
            || this.policy.global.count == 0
            || limits.consumer_inbox_messages == 0
            || limits.consumer_inbox_peer_messages == 0
        {
            return;
        }
        let key = &state.address.key;
        if inbox
            .iter()
            .any(|(p, h, _)| authenticated(peers, *p, *h).is_some_and(|s| s.address.key == *key))
        {
            return;
        }
        let class = ingress_class(state);
        let active = this.claims.iter().any(|(k, _)| k == key);
        if let Some(waiter) = this.waiting.get_mut(key) {
            if active && !waiter.reoffered {
                // A too-small claim must not erase a newer larger whole head.
                // Retain its first new refusal for the next fitting grant.
                let old_class = waiter.class;
                *waiter = Waiting {
                    peer,
                    hash,
                    bytes,
                    class,
                    reoffered: true,
                };
                if old_class != class {
                    this.order[old_class].retain(|k| k != key);
                    this.order[class].push_back(key.clone());
                }
            }
            return;
        }
        this.waiting.insert(
            key.clone(),
            Waiting {
                peer,
                hash,
                bytes,
                class,
                reoffered: false,
            },
        );
        this.order[class].push_back(key.clone());
    }
    /// `Hub::route` for one consumer, deciding by those two.
    fn route_by_scanning(
        peers: &HashMap<ConnectionKey, PeerState>,
        to: &mut ConsumerState,
        policy: Policy,
        limits: &TransportLimits,
        stats: &mut TransportStats,
        batch: SessionMessages,
    ) {
        to.ingress_claims
            .get_or_insert_with(|| IngressClaims::new(policy))
            .prune(peers, &to.inbox);
        for (peer, hash, message) in batch {
            let incoming = (peer, hash, message.len());
            let held = to.inbox.len();
            reclaim_excess_by_scanning(peers, to, incoming, policy, limits, stats);
            RECALLS.set(RECALLS.get() + held - to.inbox.len());
            let claims = to.ingress_claims.as_mut().unwrap();
            let (count, bytes) = to.inbox_by_peer.get(&peer).copied().unwrap_or_default();
            if !claims.allows(peers, incoming, to.inbox.len(), to.inbox_bytes, limits)
                || to.inbox.len() >= limits.consumer_inbox_messages
                || to.inbox_bytes + message.len() > limits.consumer_inbox_bytes
                || count >= limits.consumer_inbox_peer_messages
                || bytes + message.len() > limits.consumer_inbox_peer_bytes
            {
                refused_by_scanning(claims, peers, &to.inbox, incoming, limits);
                stats.inbox_dropped_messages += 1;
                stats.inbox_dropped_bytes += message.len() as u64;
                continue;
            }
            claims.accepted(peers, peer, hash);
            to.inbox_bytes += message.len();
            to.inbox_by_peer
                .insert(peer, (count + 1, bytes + message.len()));
            to.inbox.push_back((peer, hash, message));
        }
    }
    /// The admission part of `Hub::service`.
    fn take(
        peers: &HashMap<ConnectionKey, PeerState>,
        to: &mut ConsumerState,
        policy: Policy,
        limits: &TransportLimits,
        stats: &mut TransportStats,
    ) -> SessionMessages {
        let delivered = to
            .admission
            .get_or_insert_with(|| FairInbox::new(policy))
            .take(peers, &mut to.inbox, stats);
        to.inbox_bytes = 0;
        to.inbox_by_peer.clear();
        for (peer, _, message) in &to.inbox {
            to.inbox_bytes += message.len();
            let counts = to.inbox_by_peer.entry(*peer).or_default();
            counts.0 += 1;
            counts.1 += message.len();
        }
        to.ingress_claims
            .get_or_insert_with(|| IngressClaims::new(policy))
            .boundary(peers, &to.inbox, limits);
        delivered
    }
    #[allow(clippy::type_complexity)]
    fn claims_of(
        to: &ConsumerState,
    ) -> (
        Vec<(Vec<u8>, (ConnectionKey, [u8; 64], usize, usize, bool))>,
        Vec<(Vec<u8>, (ConnectionKey, [u8; 64], usize, usize, bool))>,
        [VecDeque<Vec<u8>>; 2],
    ) {
        let claims = to.ingress_claims.as_ref().unwrap();
        let fields = |w: &Waiting| (w.peer, w.hash, w.bytes, w.class, w.reoffered);
        (
            claims
                .waiting
                .iter()
                .map(|(k, w)| (k.clone(), fields(w)))
                .collect(),
            claims
                .claims
                .iter()
                .map(|(k, w)| (k.clone(), fields(w)))
                .collect(),
            claims.order.clone(),
        )
    }
    /// The index only saves reading: over random drains, services and session changes, `Hub::route`
    /// keeps, recalls, refuses and promises places exactly as reading the inbox every time does.
    #[test]
    fn the_inbox_index_decides_as_a_scan_does() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 16) as usize % n
        };
        let (mut kept, mut recalls, mut refusals, mut promised) = (0, 0, 0, 0);
        let mut hub = recurring_hub(TransportLimits::default(), None);
        for round in 0..3000 {
            let largest = [3, 12][below(2)];
            // A few large records among small ones: what may be recalled is often too little.
            let uneven = below(2) == 0;
            let limits = TransportLimits {
                consumer_inbox_messages: 1 + below(14),
                consumer_inbox_bytes: largest + below(80),
                consumer_inbox_peer_messages: 1 + below(8),
                consumer_inbox_peer_bytes: largest + below(40),
                ..Default::default()
            };
            let global = Limit {
                count: limits.consumer_inbox_messages,
                bytes: limits.consumer_inbox_bytes,
            };
            let policy = Policy {
                global,
                reserved: [0; 2].map(|_| Limit {
                    count: below(global.count / 2 + 1),
                    bytes: below(global.bytes / 2 + 1),
                }),
            };
            hub.handle.limits = limits.clone();
            hub.handle.admission_policy = Some(policy);
            hub.handle.peers.clear();
            hub.handle.stats = TransportStats::default();
            hub.consumers[Consumer::Bft as usize] = ConsumerState {
                attached: true,
                ..Default::default()
            };
            let mut keys = Vec::new();
            for port in 1..=3 + below(6) as u16 {
                let tier = [PeerTier::Other, PeerTier::Other, PeerTier::CurrentRoster][below(3)];
                let (key, mut state) = peer(tier, port);
                if port > 1 && below(4) == 0 {
                    // Another session of an identity already here.
                    state.address.key = hub.handle.peers[&keys[0]].address.key.clone();
                }
                hub.handle.peers.insert(key, state);
                keys.push(key);
            }
            let mut scanned = ConsumerState {
                attached: true,
                ..Default::default()
            };
            let mut stats = TransportStats::default();
            for _ in 0..12 {
                let batch: SessionMessages = (0..1 + below(30))
                    .map(|_| {
                        let key = keys[below(keys.len())];
                        let mut hash = hub.handle.peers[&key].handshake_hash;
                        if below(12) == 0 {
                            hash[0] ^= 0x80; // a session that is gone
                        }
                        let bytes = match uneven {
                            true if below(3) > 0 => 1,
                            true => largest - below(2),
                            false => 1 + below(largest),
                        };
                        (key, hash, vec![0x81; bytes])
                    })
                    .collect();
                let before = stats.inbox_dropped_messages;
                let n = batch.len();
                hub.route(batch.clone());
                route_by_scanning(
                    &hub.handle.peers,
                    &mut scanned,
                    policy,
                    &limits,
                    &mut stats,
                    batch,
                );

                let indexed = &mut hub.consumers[Consumer::Bft as usize];
                assert_eq!(indexed.inbox, scanned.inbox, "round {round}");
                assert_eq!(indexed.inbox_bytes, scanned.inbox_bytes, "round {round}");
                assert_eq!(
                    indexed.inbox_by_peer, scanned.inbox_by_peer,
                    "round {round}"
                );
                assert_eq!(claims_of(indexed), claims_of(&scanned), "round {round}");
                let counted =
                    |s: &TransportStats| (s.inbox_dropped_messages, s.inbox_dropped_bytes);
                assert_eq!(counted(&hub.handle.stats), counted(&stats), "round {round}");
                let recalled = RECALLS.take();
                let refused = (stats.inbox_dropped_messages - before) as usize - recalled;
                kept += n - refused;
                recalls += recalled;
                refusals += refused;
                promised += claims_of(&scanned).1.len();

                if below(3) == 0 {
                    let peers = &hub.handle.peers;
                    assert_eq!(
                        take(peers, indexed, policy, &limits, &mut hub.handle.stats),
                        take(peers, &mut scanned, policy, &limits, &mut stats),
                        "round {round}"
                    );
                }
                if below(3) == 0 {
                    let state = hub.handle.peers.get_mut(&keys[below(keys.len())]).unwrap();
                    match below(3) {
                        0 => state.handshake_hash[1] ^= 1 + below(255) as u8,
                        1 => state.reconnecting = !state.reconnecting,
                        _ => {
                            state.tier = [PeerTier::Other, PeerTier::CurrentRoster][below(2)];
                        }
                    }
                }
            }
        }
        // The sequences reach every kind of decision.
        let too_few = TOO_FEW.take();
        println!(
            "kept {kept}, recalled {recalls}, refused {refusals}, promised {promised}, \
             found too little to recall {too_few} times"
        );
        assert!(kept > 10_000 && recalls > 1_000 && refusals > 10_000 && promised > 1_000);
        assert!(too_few > 1_000);
    }

    std::thread_local! {
        static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static RECALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The scans that found something to recall, and too little.
        static TOO_FEW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    /// Counts the inbox records the index is made from and the searches for a recall read.
    pub(super) fn count_read() {
        READS.set(READS.get() + 1);
    }
    /// The inbox records one drain of `batch` reads.
    fn reads_of(hub: &mut Hub, batch: SessionMessages) -> usize {
        READS.set(0);
        hub.route(batch);
        READS.get()
    }
    /// The dispatch thread routes a drain with the hub locked, which every service waits for. At the
    /// real limits, a drain of messages a full inbox has no room for reads it a few times in all,
    /// not again for each message.
    #[test]
    fn a_drain_into_a_full_inbox_reads_it_a_few_times_in_all() {
        let refused = |hub: &mut Hub, batch: SessionMessages, most_kept: usize| {
            let (n, dropped) = (batch.len(), hub.handle.stats.inbox_dropped_messages);
            let reads = reads_of(hub, batch);
            let dropped = (hub.handle.stats.inbox_dropped_messages - dropped) as usize;
            assert!(dropped + most_kept >= n, "{dropped} of {n} refused");
            assert!(reads <= 5 * 8192, "{reads} records read for {n} messages");
        };
        let (mut hub, keys) = full_limits_hub(10);
        for from in 0..8 {
            hub.route(sent(&keys, from, 1024, 3));
        }
        assert_eq!(hub.consumers[Consumer::Bft as usize].inbox.len(), 8192);
        // Over its share, and first in the inbox only at record 7,168.
        refused(&mut hub, sent(&keys, 7, 2048, 3), 0);
        // Not in the inbox, and too small to take the place of any record there.
        refused(&mut hub, sent(&keys, 8, 2048, 1), 0);
        // Not in the inbox, whose free place is promised to the peer refused above.
        service_admission(&mut hub);
        for from in 0..8 {
            hub.route(sent(&keys, from, 1024, 3));
        }
        refused(&mut hub, sent(&keys, 9, 2048, 3), 1);
        // Not in the inbox, where small records may be recalled for it, but too few of them.
        let (mut hub, keys) = full_limits_hub(17);
        for key in &keys[..8] {
            hub.handle.peers.get_mut(key).unwrap().tier = PeerTier::CurrentRoster;
        }
        for from in 0..16 {
            hub.route(sent(&keys, from, 1, 4 * 1024 * 1024 - 511));
        }
        for from in 0..16 {
            hub.route(sent(&keys, from, 511, 1));
        }
        let inbox = &hub.consumers[Consumer::Bft as usize];
        assert_eq!(
            (inbox.inbox.len(), inbox.inbox_bytes),
            (8192, 64 * 1024 * 1024)
        );
        refused(&mut hub, sent(&keys, 16, 2048, 4200), 0);
    }
    #[test]
    fn a_drain_into_a_full_inbox_reads_it_a_few_times_in_all_control() {
        let (mut hub, keys) = full_limits_hub(8);
        for from in 0..8 {
            assert_eq!(reads_of(&mut hub, sent(&keys, from, 1024, 3)), 0);
        }
        assert_eq!(hub.consumers[Consumer::Bft as usize].inbox.len(), 8192);
        assert_eq!(hub.handle.stats.inbox_dropped_messages, 0);
    }
}
