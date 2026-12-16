// Presence flags Zig supports: a stub marker and a swallowed error. Zig has no
// `finally`, so the flag reading one does not apply. Two units, under the cohesion floor.

const retries = 3;

pub fn loadConfig(path: []const u8) []const u8 {
    // deadhead-expect: stub_marker
    // TODO: validate the parsed config before returning
    return readFile(path);
}

pub fn fetch(url: []const u8) i32 {
    var i: usize = 0;
    while (i < retries) : (i += 1) {
        // deadhead-expect: empty_catch, swallowed_handler
        request(url) catch {};
    }
    return 0;
}
