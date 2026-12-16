// A near-miss pair: the same flat sequence bar one extra statement, clearing the
// similarity threshold without being exact.

// deadhead-expect: near_duplicate
pub fn renderLeft(node: Node, depth: usize) []const u8 {
    const pad = repeat("  ", depth);
    const head = concat(pad, node.name);
    const body = concat(pad, node.summary);
    const foot = concat(pad, node.footer);
    const size = head.len + body.len;
    const parts = [_][]const u8{ head, body, foot };
    const count = parts.len + size;
    return join(parts, "\n", count);
}

// deadhead-expect: near_duplicate
pub fn renderRight(node: Node, depth: usize) []const u8 {
    const pad = repeat("  ", depth);
    const head = concat(pad, node.name);
    const body = concat(pad, node.summary);
    const foot = concat(pad, node.footer);
    const size = head.len + body.len;
    const parts = [_][]const u8{ head, body, foot };
    const count = parts.len + size;
    reverse(parts);
    return join(parts, "\n", count);
}
