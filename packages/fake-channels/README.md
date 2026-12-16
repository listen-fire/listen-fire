# @listen-fire/fake-channels

Stand-in implementations of the third-party services listen-fire talks to, with a control door to seed and inspect them. Start it with `fake-channels`.

## Settings

| Variable | Default | What it does |
| --- | --- | --- |
| `FAKE_CHANNELS_PORT` | `5556` | The port to listen on. `0` takes a free port; the line it prints names the one taken. |
| `FAKE_CHANNELS_HOST` | `127.0.0.1` | The address to listen on. The default answers only a client on the same machine. Name another address to reach the fake from another container; the line it prints shows the address in use. |
| `FAKE_SLACK_TS_BASE` | unset | A whole number of seconds. When set, each message Slack's routes make gets the next second after it as its `ts` (`<base + n>.000100`), so two runs of one program on a fresh fake write the same ids. Unset, a `ts` reads as the instant it was made. |
