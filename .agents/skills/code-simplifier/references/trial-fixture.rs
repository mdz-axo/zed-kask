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

#[allow(dead_code)]
fn intentionally_suppressed() -> i32 {
    1
}
