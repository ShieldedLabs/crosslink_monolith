// Additional source-slice proofs. Included by machine_arithmetic.py, not alone.
// All round/identifier bits remain production-width; mocks carry explicit proof
// premises and do not claim crypto, row provenance, storage, or full refinement.
mod vote_guard_boundary {
    use super::*;
    use super::group_boundary::CertKind;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    /* EXTRACT:STATUS */
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    /* EXTRACT:STEP */
    #[derive(Clone, Copy)]
    struct Content { round: Round, valid_round: Option<Round>, id: Id }
    #[derive(Clone, Copy)]
    struct Header { content: Content }
    #[derive(Clone, Copy)]
    struct Proposal { header: Header }
    #[derive(Clone, Copy)]
    struct SlotRef { index: usize }
    #[derive(Clone, Copy)]
    struct Certified { proposal: SlotRef, certificate: CertKind }
    #[derive(Clone)]
    struct Descriptor {
        height: BftHeight64, round: Round, step: Step, slot: Option<SlotRef>,
        statuses: [Status; 1], justified: bool, locked_round: Option<Round>,
        locked_id: Option<Id>, valid_round: Option<Round>, vc: Option<Certified>,
        intents: [Option<VoteContent>; 3],
    }
    enum Selection { Pv(Option<Id>) }
    enum Target { All }
    trait Sink {}
    struct Noop;
    impl Sink for Noop {}
    struct Engine {
        config: Config, descriptor: Descriptor, header: Header,
        row_weight: u64, me: usize, emitted: Option<VoteContent>,
        // Volatile install-time host check in flight (#521); any value.
        asking: [u8; 1],
    }
    impl Engine {
        fn c(&self) -> &Config { &self.config }
        fn d(&self) -> &Descriptor { &self.descriptor }
        fn proposal(&self, _: SlotRef) -> Proposal { Proposal { header: self.header } }
        fn row_weight(&self, _: VoteKind, _: Option<Option<Id>>) -> u64 { self.row_weight }
        fn stage_selected(&mut self, k: CertKind, _: Selection) -> Result<CertKind> { Ok(k) }
        fn commit(&mut self, d: Descriptor) -> Result<()> { self.descriptor = d; Ok(()) }
        fn materialize(&mut self, k: VoteKind) -> Result<()> {
            self.emitted = self.descriptor.intents[k as usize];
            Ok(())
        }
        fn emit_vote(&mut self, _: VoteKind, _: Target, _: &mut impl Sink) -> Result<()> { Ok(()) }
        fn choice(&self) -> Option<Option<Id>> {
            /* EXTRACT:PV_CHOICE */
            choice
        }
        fn apply_polka(&mut self, sink: &mut impl Sink) -> Result<()> {
            loop {
                let step = self.d().step;
                /* EXTRACT:PC_BRANCH */
                return Ok(());
            }
        }
    }
    fn header_round_valid(p: Content) -> bool { /* EXTRACT:HEADER_ROUND */ }
    fn status() -> Status {
        if kani::any() { Status::Invalid } else { Status::Valid }
    }
    fn engine() -> Engine {
        let round: u64 = kani::any();
        let present: bool = kani::any();
        Engine {
            config: config(1, false),
            descriptor: Descriptor {
                height: BftHeight64(1), round, step: Step::Propose,
                slot: if present { Some(SlotRef { index: 0 }) } else { None },
                statuses: [status()], justified: kani::any(),
                locked_round: kani::any(), locked_id: kani::any(), valid_round: kani::any(),
                vc: None, intents: [None; 3],
            },
            header: Header { content: Content { round, valid_round: kani::any(), id: kani::any() } },
            row_weight: 0, me: 0, emitted: None, asking: [kani::any()],
        }
    }

    #[kani::proof]
    #[kani::unwind(33)]
    fn pv_choice_implies_kernel_may_pv_all_u64() {
        let e = engine();
        let p = e.header.content;
        let polka_at_valid_round: bool = kani::any();
        // Interface assumptions, NOT properties of the mocks:
        // 1. Accepted header's valid round is strictly older than its round.
        // 2. justified for a supplied valid-round claim implies genuine polka.
        kani::assume(header_round_valid(p));
        kani::assume(!(e.d().justified && p.valid_round.is_some()) || polka_at_valid_round);
        if let Some(Some(chosen)) = e.choice() {
            assert_eq!(chosen, p.id);
            assert!(e.d().slot.is_some());
            assert_eq!(e.d().statuses[0], Status::Valid);
            let witness = p.valid_round.filter(|_| polka_at_valid_round);
            let kernel_may_pv = e.d().locked_round.is_none()
                || e.d().locked_id == Some(chosen)
                || match (e.d().locked_round, witness) {
                    (Some(lr), Some(vr)) => lr <= vr && vr < e.d().round,
                    _ => false,
                };
            assert!(kernel_may_pv);
        }
    }

    // Assertion helper: compare all identifier bytes without a library memcmp
    // loop, so the actual control loop can use a tight, CHECKED unwind bound.
    fn same_id(a: Id, b: Id) -> bool {
        a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3]
        && a[4] == b[4] && a[5] == b[5] && a[6] == b[6] && a[7] == b[7]
        && a[8] == b[8] && a[9] == b[9] && a[10] == b[10] && a[11] == b[11]
        && a[12] == b[12] && a[13] == b[13] && a[14] == b[14] && a[15] == b[15]
        && a[16] == b[16] && a[17] == b[17] && a[18] == b[18] && a[19] == b[19]
        && a[20] == b[20] && a[21] == b[21] && a[22] == b[22] && a[23] == b[23]
        && a[24] == b[24] && a[25] == b[25] && a[26] == b[26] && a[27] == b[27]
        && a[28] == b[28] && a[29] == b[29] && a[30] == b[30] && a[31] == b[31]
    }
    fn same_optional_id(a: Option<Id>, b: Option<Id>) -> bool {
        match (a, b) { (None, None) => true, (Some(a), Some(b)) => same_id(a, b), _ => false }
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn pc_emission_implies_current_polka_and_lock_all_u64() {
        let mut e = engine();
        let total: u64 = kani::any();
        kani::assume(total <= u64::MAX / 3);
        e.config.total = total;
        e.row_weight = kani::any();
        let selector: u8 = kani::any();
        kani::assume(selector < 5);
        e.descriptor.step = match selector {
            0 => Step::PreRound, 1 => Step::Propose, 2 => Step::Prevote,
            3 => Step::Precommit, _ => Step::Decided,
        };
        let observer: bool = kani::any();
        e.me = if observer { usize::MAX } else { 0 };
        let current_polka: bool = kani::any();
        // Authentic distinct matching PV rows with a quorum imply a polka.
        // row_weight itself is supplied, not recomputed/proved by this mock.
        kani::assume(!e.c().quorum(e.row_weight) || current_polka);
        let original_step = e.d().step;
        let original_lock_round = e.d().locked_round;
        let original_lock_id = e.d().locked_id;
        e.apply_polka(&mut Noop).unwrap();
        if let Some(v) = e.emitted {
            assert_eq!(original_step, Step::Prevote);
            assert!(!observer);
            assert_eq!(v.kind, VoteKind::Precommit);
            assert_eq!(v.round, e.d().round);
            assert!(same_optional_id(v.id, Some(e.header.content.id)));
            assert_eq!(e.d().statuses[0], Status::Valid);
            assert!(current_polka);
            assert_eq!(e.d().locked_round, Some(v.round));
            assert!(same_optional_id(e.d().locked_id, v.id));
            assert_eq!(e.d().valid_round, Some(v.round));
        }
        if original_step == Step::Precommit {
            assert!(e.emitted.is_none());
            assert_eq!(e.d().locked_round, original_lock_round);
            assert!(same_optional_id(e.d().locked_id, original_lock_id));
        }
    }
}
