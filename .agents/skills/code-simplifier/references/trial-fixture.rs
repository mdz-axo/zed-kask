pub fn public_entry(value: i32) -> i32 {
    let doubled = value * 2;
    used_private(doubled)
}

fn used_private(value: i32) -> i32 {
    value + 1
}

fn dead_private(value: i32) -> i32 {
    value - 1
}

fn unreachable_private() -> i32 {
    return 7;
    0
}

// Fixture: the attribute is the construct under test, not suppression debt —
// this file exists so the code-simplifier trial can observe a suppressed dead
// item. Justification for the baseline entry, per check-no-new-dead-code-allows.
#[allow(dead_code)]
fn intentionally_suppressed() -> i32 {
    1
}
