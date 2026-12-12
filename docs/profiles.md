# Profile reference

A profile is one TOML file describing one simulated device. Print any built-in preset to start
from: `periphsim presets scale-continuous > my-scale.toml`.

```toml
name = "Scale (continuous)"          # shown in the UI, used by the API (slug: scale-continuous)
description = "free text"            # optional

[transport]  # where bytes go
[fields.*]   # values that change between frames
[frames.*]   # how a frame is laid out
[send]       # when frames are sent
[[reply]]    # answers to incoming requests
[faults]     # deliberate misbehaviour
```

## `[transport]`

| kind | keys | behaviour |
|---|---|---|
| `tcp_server` | `bind = "0.0.0.0:4001"`, `max_clients` | Listens; frames go to every connected client. |
| `tcp_client` | `connect = "127.0.0.1:2077"`, `reconnect_ms = 2000` | Dials out and keeps redialling, like RFID readers in client mode. |
| `udp` | `bind = "0.0.0.0:0"`, `target = "127.0.0.1:10110"` | Sends datagrams to `target`. Replies go back to whoever sent the request. Without a target, frames go to every address that has sent something. |
| `serial` | `port`, `baud = 9600`, `data_bits = 8`, `parity = "none"\|"odd"\|"even"`, `stop_bits = 1\|2`, `flow = "none"\|"software"\|"hardware"` | Real COM port, network serial port (RFC 2217) or virtual port. |

Serial `port` values:

- `"COM5"`, `"/dev/ttyUSB0"`: a real port or a USB-serial adapter.
- `"rfc2217:127.0.0.1:4001"`: a network serial port (RFC 2217) on that TCP address; the application
  opens `rfc2217://127.0.0.1:4001`. No driver, any OS, one client at a time. The line settings the
  client sets are compared with `baud`/`data_bits`/`parity`/`stop_bits`.
- `"virtual"` (Linux/macOS): creates a pseudo terminal. The status line shows its path (`/dev/pts/N`).
  On Windows it becomes a network serial port on a free port of 127.0.0.1.
- `"virtual:/tmp/ttyScale"`: the same, plus a symlink with a fixed name your application can be configured with.

Every transport retries on failure (port busy, peer away, cable pulled) until the device is stopped.

## `[fields.<name>]`

Each rendered frame advances every generator once, in the order they are written.

| gen | keys | example output |
|---|---|---|
| `const` | `value` | `42.5`, `"ST"` |
| `list` | `values = [...]`, `order = "sequence"\|"random"` | next item |
| `range` | `min`, `max`, `decimals = 0` | uniform random number |
| `counter` | `start = 0`, `step = 1`, `max` (wraps to start) | `0, 1, 2, …` |
| `hex` | `bytes`, `prefix` | `"E2000017…"` (random) |
| `ean13` | `prefix` (up to 12 digits) | valid EAN-13 |
| `walk` | `min`, `max`, `rest = 0`, `rate = 0.35`, `noise = 0`, `resolution = 0.1`, `hold = 10`, `idle = 10` | a load placed on a scale: rises, settles, holds, is removed |
| `pick` | `when = "<field>"` (or `"!<field>"`), `then`, `else` | chooses by another field |
| `time` | `format` (chrono, e.g. `"%H%M%S"`) | local time |
| `csv` | `path` (relative to the profile file), `column` (header name or index), `order` | values from a file |

`walk` also publishes `<name>_stable` (true while idle or holding), which `pick` and templates can use.

In the UI or through the API you can override any field with a fixed value. The override persists
until cleared. A one-shot value can also be passed with a single trigger.

## `[frames.<name>]`

Each frame sets exactly one of `text` or `bytes`.

### Text frames

```toml
text = "{status},GS,{weight:+09.1}kg\r\n"
```

- `{field}` or `{field:spec}`. The spec is `[<|>][+][0][width][.precision][d|f|x|X|b|s]`.
  Examples: `+09.1` gives `+000250.5`, `04X` gives `00FF`, `>8` right-aligns, `.2` gives two decimals.
- `{{` and `}}` produce literal braces.
- `{@xor8(1..-1)}` inserts a computed checksum, as ASCII hex by default (NMEA style).
- `{@len}` inserts a computed length, as ASCII decimal by default.

### Byte frames

A list of tokens:

```toml
bytes = ["@len:u8", "00 EE 00", "{epc:hex}", "@crc16_mcrf4xx:le"]
```

| token | meaning |
|---|---|
| `"A0 01"`, `"0xA0"`, `"a001"` | literal bytes |
| `"text:OK\r\n"` | literal ASCII |
| `"{f}"`, `"{f:ascii:05}"`, `"{f:+08.2}"` | field as ASCII (optional format spec) |
| `"{f:hex}"` | field is a hex string, sent as raw bytes |
| `"{f:u8}"` `"{f:i8}"` `"{f:u16be}"` `"{f:u16le}"` `"{f:i16be}"` `"{f:i16le}"` `"{f:u32be}"` `"{f:u32le}"` `"{f:i32be}"` `"{f:i32le}"` | integer; out-of-range values are an error, not silently truncated |
| `"{f:f32be}"`, `"{f:f32le}"` | IEEE-754 float |
| `"{f:bcd}"`, `"{f:bcd:3}"` | packed BCD, optionally fixed to N bytes |
| `"@len:u8"`, `":u16be"`, `":u16le"`, `":u32be"`, `":u32le"`, `":ascii"`, `":hex"` | number of bytes after this token up to the end of the frame |
| `"@len(3..-2):u8"` | length of an explicit range (negative end = from the end of the frame) |
| `"@sum8"` `"@xor8"` `"@lrc8"` `"@crc16_modbus"` `"@crc16_mcrf4xx"` `"@crc16_ccitt"` `"@crc16_xmodem"` `"@crc32"` | checksum over everything before it |
| `"@xor8(1..)"`, `"@sum8(1..-1)"` | checksum over a range. Start is absolute; a negative end counts back from the checksum itself |
| `…:le`, `…:be`, `…:hex`, `…:hexl` | checksum output: binary little/big endian, or ASCII hex upper/lower |

The default checksum byte order is little endian for `crc16_modbus` and `crc16_mcrf4xx` (as those
protocols send it) and big endian for the others.

## `[send]`

| key | default | |
|---|---|---|
| `mode` | `"manual"` | `"interval"` sends on a timer; `"manual"` only on trigger (button or API) and replies |
| `interval_ms` | `1000` | |
| `jitter_ms` | `0` | random extra 0..jitter per tick |
| `frame` | first frame | frame used by the timer and the Send button |
| `on_connect` | `false` | send one frame as soon as a peer connects |
| `count` | unlimited | stop the timer after N frames |

## `[[reply]]`

```toml
[[reply]]
match = "Q\r\n"          # text (default), "hex:01 03", "regex:(?s-u)\\x01\\x03.{6}", or "any"
frame = "reading"
delay_ms = 30            # device processing time
```

Incoming bytes are buffered per peer. Every complete match is answered, earliest first, so requests
split across packets, or several requests in one packet, are handled the way a real device would
handle them. Regexes run on bytes: use `(?s-u)` to match arbitrary binary data.

## `[faults]`

All keys can also be changed live in the UI and through the API.

| key | |
|---|---|
| `delay_ms`, `jitter_ms` | latency before each frame |
| `drop` | probability (0..1) that a frame is silently dropped |
| `corrupt` | probability that one bit in one byte is flipped |
| `garbage` | probability that 1 to 8 random bytes are sent before the frame |
| `split`, `split_gap_ms` | send each frame in N pieces with a pause between them (tests your framing/buffering) |

## Sessions

A session file lists several devices:

```toml
[[device]]
file = "scale.toml"      # relative to the session file
autostart = true

[[device]]
text = '''
name = "inline device"
...
'''
```

The UI keeps its session in `periphsim-session.toml` next to the executable.
`periphsim run` accepts profiles, sessions and `preset:<id>` in any mix.
