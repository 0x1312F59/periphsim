# periphsim

Simulate peripherals such as weighing scales, UHF RFID readers, barcode scanners, Modbus sensors and
GPS receivers over **TCP, UDP or serial ports**, so you can build and test the software that talks to
them without the hardware on your desk.

One portable executable with a desktop UI, a headless CLI, and an HTTP API for automated tests.

![periphsim: an RFID reader streaming tags to a connected client](docs/screenshot.png)

## Why

Integration code for scales, readers and scanners is often written against a device that sits in a
warehouse, a gate or a production line. The protocols themselves are usually simple and documented:
a line of ASCII on RS232, a length-prefixed binary frame with a CRC on TCP. periphsim lets you
describe that protocol once in a small TOML profile and then:

- run the "device" on your laptop, on a CI runner, or next to a staging server
- send frames on a timer, on a button press, or as answers to requests
- pin field values ("tap card `E200…`", "weight = 1250.5 kg") or let them be generated
- break things on purpose: latency, dropped frames, flipped bits, junk bytes, frames split into pieces
- watch every byte in both directions

## Features

- **Transports:** TCP server, TCP client (with reconnect), UDP, and serial (RS232/RS485) through real
  COM ports, a **network serial port** (RFC 2217, no driver, any OS) or a pseudo terminal on
  Linux/macOS.
- **Frames:** text templates (`"{status},GS,{weight:+09.1}kg\r\n"`) or byte layouts
  (`["@len:u8", "00 EE 00", "{epc:hex}", "@crc16_mcrf4xx:le"]`) with computed lengths and checksums
  (sum8, xor8, lrc8, CRC-16 Modbus/MCRF4XX/CCITT/XMODEM, CRC-32).
- **Field generators:** constant, list, random range, counter, random hex, valid EAN-13, a
  "load on a scale" random walk with a stable flag, conditional values, time, and CSV columns.
- **Reply rules:** match incoming text, hex or a byte regex and answer with a frame. Partial and
  batched requests are buffered per peer.
- **Fault injection:** delay, jitter, drop, corrupt, junk prefix and split, all changeable while
  running.
- **Desktop UI:** a fixed-size desktop window (menu bar, toolbar, device list, status bar; no resizing) and per
  device a *Run* tab (send, fixed values, raw bytes, faults, monitor) and a *Settings* tab where every
  part of the device is a form with a live preview. No TOML needed; the text form stays available
  for experts.
- **Control API:** start/stop, trigger frames with one-shot field values, send raw bytes, and set
  overrides and faults from tests.
- **Portable:** a single `periphsim.exe` with the session saved next to it. No installer and no
  runtime.

## Quick start

### Desktop

1. Start `periphsim.exe`. **File > New device** (Ctrl+N) and pick the template closest to your
   device, e.g. *Weighing scale - continuous output*. Templates describe a common way a kind of device
   talks; they are not tied to a brand or model.
2. The *Settings* tab opens at **Connection**: choose TCP server, TCP client, UDP or a serial port and
   fill in the address or COM port.
3. Optionally adjust **Data fields** (the changing values), **Messages** (text line or bytes, with
   lengths and checksums; the preview shows exactly what is sent), **Sending** (timer or manual) and
   **Replies** (answers to requests). Press **Apply**.
4. Press **Start** (F5) and point your application at the device. In the *Run* tab, **Send** (F9)
   sends a message, a ticked *Fixed value* sends exactly what you typed, and *Fault injection* adds
   delays or broken messages. Every byte shows in the monitor.

**Help > Quick start** (F1) repeats these steps inside the program.

<p>
<img src="docs/screenshot-new.png" width="49%" alt="New device dialog with generic templates">
<img src="docs/screenshot-settings.png" width="49%" alt="Settings: a binary message built from parts, with a preview">
</p>

### Command line

```sh
periphsim                                   # desktop UI
periphsim presets                           # list built-in device profiles
periphsim run preset:scale-continuous       # headless, prints traffic
periphsim presets rfid-uhf-tcp-client > reader.toml   # start your own profile from a preset
periphsim check reader.toml                 # validate and print one rendered frame
```

Example: a reader that connects to your backend on port 2077, then pushes tags from a test.

```sh
periphsim run reader.toml --api 127.0.0.1:8790 &
curl -X POST localhost:8790/devices/rfid-reader-client/trigger \
     -H 'content-type: application/json' \
     -d '{"fields": {"epc": "E2000017221101441890ABCD"}}'
```

## Built-in presets

| id | device | transport |
|---|---|---|
| `empty` | A blank device to fill in yourself | TCP server |
| `rfid-uhf-tcp-client` | UHF RFID reader, binary frame (length, address, command, status, EPC, CRC-16) pushed to your server | TCP client |
| `rfid-uhf-tcp-server` | Same reader listening for your application | TCP server |
| `scale-continuous` | Weighing indicator streaming `ST/US,GS,+000250.5kg` | Serial |
| `scale-on-request` | Indicator answering `Q` with a reading and `Z` with `OK` | Serial |
| `barcode-tcp` | Fixed-mount scanner sending EAN-13 + CR LF | TCP server |
| `gps-nmea` | `$GPGGA` sentences with NMEA checksum | UDP |
| `modbus-rtu-sensor` | Temperature/humidity slave answering function 0x03 | Serial |

The full profile format is documented in [docs/profiles.md](docs/profiles.md).

## A profile

```toml
name = "Scale (continuous)"

[transport]
kind = "serial"
port = "virtual"          # or "COM5", "/dev/ttyUSB0", "rfc2217:127.0.0.1:4001"
baud = 9600

[fields.weight]
gen = "walk"              # a load is placed, settles, stays, is removed
min = 250.0
max = 1500.0
noise = 2.0
resolution = 0.5

[fields.status]
gen = "pick"
when = "weight_stable"
then = "ST"
else = "US"

[frames.reading]
text = "{status},GS,{weight:+09.1}kg\r\n"

[send]
mode = "interval"
interval_ms = 200
```

## Serial ports without hardware

- **Network serial port (any OS, no driver):** `port = "rfc2217:127.0.0.1:4001"` (in the UI: *Port >
  Choose > Network serial port*). The device is served with RFC 2217 (Telnet Com Port Control), the
  standard way to share a serial port over TCP. Open `rfc2217://127.0.0.1:4001` in your application,
  e.g. `serial.serial_for_url("rfc2217://127.0.0.1:4001", baudrate=9600)` in pyserial, or any serial
  library or port redirector with RFC 2217 support. The baud rate, data bits, parity and stop bits the
  application sets are checked against the device's and a mismatch is noted in the monitor. One
  application at a time, like a COM port. Use `0.0.0.0` to allow other computers.
- **Linux / macOS:** `port = "virtual"` creates a pseudo terminal. Open the path shown in the status
  line (for example `/dev/pts/3`) in your application, or use `port = "virtual:/tmp/ttyScale"` to get
  a stable symlink.
- **Windows:** a COM port that any program can open can only be created by a kernel driver, which
  periphsim does not install. `port = "virtual"` therefore becomes a network serial port on a free
  local TCP port (the status line shows its address). For an application that can only open `COMx`,
  connect two USB-serial adapters with a null-modem cable and use one in periphsim.

## Control API

Enable it in the UI (top right) or with `periphsim run … --api 127.0.0.1:8790`. `{dev}` is the
device id, its name, or its slug.

| method | path | body |
|---|---|---|
| GET | `/devices`, `/devices/{dev}` | |
| POST | `/devices/{dev}/start`, `/stop`, `/disconnect` | |
| POST | `/devices/{dev}/trigger` | `{"frame": "tag", "fields": {"epc": "E200…"}, "count": 3}` (all optional) |
| POST | `/devices/{dev}/send` | `{"hex": "02 41 03"}` or `{"text": "OK\r\n"}` |
| PUT | `/devices/{dev}/overrides` | `{"weight": "12.5", "status": null}` (`null` clears) |
| PUT | `/devices/{dev}/faults` | `{"drop": 0.1, "split": 3, "split_gap_ms": 20}` |

The API has no authentication. Bind it to `127.0.0.1` unless the network is trusted.

## Building

Requires Rust 1.95 or newer (egui 0.38).

```sh
cargo build --release                 # target/release/periphsim
cargo test                            # unit + end-to-end tests (real sockets, a PTY on Unix)
```

Windows executable from Linux, via [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild):

```sh
pip install ziglang && cargo install cargo-zigbuild
rustup target add x86_64-pc-windows-gnu
cargo zigbuild --release -p periphsim --target x86_64-pc-windows-gnu
```

`Cargo.lock` pins `socket2` to 0.6.5: 0.6.6 does not compile for `x86_64-pc-windows-gnu`.

The README screenshots are rendered headless with live traffic:
`cargo test -p periphsim screenshot -- --ignored` (needs a GPU or the lavapipe Vulkan driver).

### Layout

```
crates/periphsim-core     profiles, field generators, frame templates, checksums (no I/O)
crates/periphsim-engine   tokio runtime: transports, device tasks, fault injection, HTTP API
crates/periphsim          the executable: egui desktop UI + CLI
profiles/                 built-in presets (embedded in the binary)
```

## Limitations

- **Windows build not yet tested on Windows hardware:** the Windows `.exe` is cross-compiled. The
  engine and tests run on Linux, but the UI has not been exercised on a real Windows machine yet.
- **Presets are generic:** they model common ways each class of device communicates, not any
  particular product. Adjust the frame layout to the protocol document of your device.
- **No protocol state machines:** reply rules are stateless pattern → frame mappings. A Modbus slave
  with a register map, or a reader with a login handshake, needs one rule per request shape.
- **No camera or video:** CCTV snapshots and RTSP are not implemented. USB HID devices (keyboard-wedge
  scanners) are not simulated either.
- **Unauthenticated API:** the control API has no authentication.

## Roadmap

- Record and replay: a proxy mode that sits between a real device and the application, records the
  traffic, and plays it back later.
- Scriptable replies (Rhai) for stateful protocols.
- HTTP snapshot / MJPEG camera from a folder of images; RTSP via a bundled media server.
- Modbus register maps; keyboard-wedge scanner (HID) simulation.

## License

MIT

The bundled fonts (Noto Sans, DejaVu Sans Mono in `crates/periphsim/assets/fonts`) are under their own
permissive licenses, see the `LICENSE-*.txt` files there.
