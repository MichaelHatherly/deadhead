// Presence flags: a stub marker and a swallowed exception. C# rejects a `return` inside a
// `finally`, so no unit plants one. Two units, under the cohesion floor.

public class FlagOps {
    public const int RETRIES = 3;

    public string loadConfig(string path) {
        // deadhead-expect: stub_marker
        // TODO: validate the parsed config before returning
        return readFile(path);
    }

    public int fetch(string url) {
        for (int i = 0; i < RETRIES; i++) {
            try {
                return request(url);
                // deadhead-expect: empty_catch, swallowed_handler
            } catch (Exception) {
            }
        }
        return 0;
    }
}
