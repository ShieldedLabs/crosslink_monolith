// Independent time grid in seconds. A strike pauses requests. Missing
// deliveries affect ordering only. No event here authenticates evidence.
pub fn compare() {
    let start = Instant::now();
    let mut checked = 0;
    for mut history in 0..7usize.pow(6) {
        let mut strikes = Strikes::default();
        let mut failures = DeliveryFailures { count: 0, halved_at: start };
        let (mut time, mut next_decay, mut misses) = (0u64, 300, 0u32);
        let mut recent = Vec::new();
        for _ in 0..6 {
            let event = history % 7;
            history /= 7;
            time += [0, 0, 1, 299, 300, 600, 0][event];
            let now = start + Duration::from_secs(time);
            match event {
                0 => {
                    strikes.strike(now);
                    if recent.last().is_some_and(|&last| time - last >= 600) {
                        recent.clear();
                    }
                    recent.push(time);
                }
                1 => {
                    failures.current(now);
                    failures.count = failures.count.saturating_add(1);
                    misses += 1;
                }
                6 => {
                    // Reconstruct the two counters, as for a new PeerTx.
                    strikes = Strikes::default();
                    failures = DeliveryFailures { count: 0, halved_at: now };
                    recent.clear();
                    next_decay = time + 300;
                    misses = 0;
                }
                _ => {}
            }
            while time >= next_decay {
                misses /= 2;
                next_decay += 300;
            }
            assert_eq!(failures.current(now), misses);
            assert_eq!(strikes.count as usize, recent.len());
            let paused = recent.last().is_some_and(|&last| {
                time - last < [1, 2, 4, 8, 16, 32, 64][recent.len() - 1]
            });
            assert_eq!(strikes.backing_off(now), paused);
            checked += 1;
        }
    }
    let mut strikes = Strikes::default();
    for _ in 0..10 {
        strikes.strike(start);
    }
    assert!(strikes.backing_off(start + Duration::from_secs(63)));
    assert!(!strikes.backing_off(start + Duration::from_secs(64)));
    strikes.strike(start + Duration::from_secs(600));
    assert!(!strikes.backing_off(start + Duration::from_secs(601)));
    assert_eq!(checked, 705894);
    println!("{checked} transaction relay counter observations");
}
