// Presence flags: a stub marker and a swallowed error. Swift has no `finally`, so no unit
// plants a return in one. Two units, under the cohesion floor.

public struct FlagOps {
    public static let retries = 3

    public func loadConfig(_ path: String) -> String {
        // deadhead-expect: stub_marker
        // TODO: validate the parsed config before returning
        return readFile(path)
    }

    public func fetch(_ url: String) -> Int {
        for _ in 0..<FlagOps.retries {
            do {
                return try request(url)
                // deadhead-expect: empty_catch, swallowed_handler
            } catch {
            }
        }
        return 0
    }
}
