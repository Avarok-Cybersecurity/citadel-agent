use super::*;

const NOW: f64 = 1_000_000.0;

fn sent(id: &str, timestamp: f64) -> Unconfirmed {
    Unconfirmed {
        id: id.into(),
        timestamp,
        index: timestamp,
    }
}

fn old(id: &str, age_ms: f64) -> Unconfirmed {
    sent(id, NOW - age_ms)
}

#[test]
fn a_message_ilm_no_longer_holds_goes_again_oldest_first() {
    let plan = plan(
        vec![old("later", 40_000.0), old("earlier", 90_000.0)],
        &HashSet::new(),
        &HashMap::new(),
        NOW,
    );
    assert_eq!(
        plan.resend,
        vec!["earlier".to_string(), "later".to_string()]
    );
    assert!(plan.give_up.is_empty());
    assert!(!plan.deferred);
}

/// Control: count `held` as gone and this fails -- every queued message would be sent twice.
#[test]
fn a_message_ilm_still_holds_is_left_to_ilm() {
    let held = HashSet::from(["queued".to_string()]);
    let plan = plan(vec![old("queued", 90_000.0)], &held, &HashMap::new(), NOW);
    assert!(plan.resend.is_empty());
    assert!(plan.deferred, "a held message is looked at again");
}

#[test]
fn a_receipt_that_may_still_be_on_its_way_is_waited_for() {
    let plan = plan(
        vec![old("just-sent", RECEIPT_GRACE_MS - 1.0)],
        &HashSet::new(),
        &HashMap::new(),
        NOW,
    );
    assert!(plan.resend.is_empty());
    assert!(plan.deferred);
}

#[test]
fn a_copy_is_given_the_same_grace_as_the_first() {
    let tries = HashMap::from([(
        "m".to_string(),
        Tries {
            count: 1,
            last_ms: NOW - 1_000.0,
        },
    )]);
    let plan = plan(vec![old("m", 900_000.0)], &HashSet::new(), &tries, NOW);
    assert!(plan.resend.is_empty());
    assert!(plan.deferred);
}

#[test]
fn a_message_never_receipted_after_every_copy_is_given_up_not_kept_silent() {
    let tries = HashMap::from([(
        "m".to_string(),
        Tries {
            count: MAX_REDELIVERIES,
            last_ms: NOW - RECEIPT_GRACE_MS,
        },
    )]);
    let plan = plan(vec![old("m", 900_000.0)], &HashSet::new(), &tries, NOW);
    assert_eq!(plan.give_up, vec!["m".to_string()]);
    assert!(plan.resend.is_empty());
}

#[test]
fn the_same_time_is_ordered_by_index() {
    let mut a = old("second", 60_000.0);
    a.index = 2.0;
    let mut b = old("first", 60_000.0);
    b.index = 1.0;
    let plan = plan(vec![a, b], &HashSet::new(), &HashMap::new(), NOW);
    assert_eq!(plan.resend, vec!["first".to_string(), "second".to_string()]);
}
