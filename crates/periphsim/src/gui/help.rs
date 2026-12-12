//! Help texts.

pub const QUICK_START: &[(&str, &str)] = &[
    (
        "1. Create a device",
        "File > New device... (Ctrl+N). Pick the template closest to your hardware, or \"Empty device\". \
         Templates describe common ways a kind of device talks; they are a starting point, not a specific product.",
    ),
    (
        "2. Say how your application connects",
        "Settings > Connection. TCP server if your application connects to the device, TCP client if the device \
         connects to your application, UDP, or a serial (COM) port.",
    ),
    (
        "3. Describe what the device sends",
        "Settings > Data fields: the values that change (weight, tag number...). Settings > Messages: the text line \
         or the bytes, with lengths and checksums. The preview shows exactly what will be sent.",
    ),
    (
        "4. Decide when it sends",
        "Settings > Sending: on a timer, or only when you press Send. Settings > Replies: answers to requests, for \
         devices your application polls.",
    ),
    ("5. Apply and start", "Press Apply, then Start (F5). Point your application at the address or port."),
    (
        "6. Test",
        "Run tab: Send (F9), fix a field to an exact value, send raw bytes, or inject faults (delays, lost or \
         corrupted messages). Every byte appears in the Monitor.",
    ),
    ("7. Automate (optional)", "Tools > Control API lets test scripts trigger messages and set values over HTTP."),
];

pub const SERIAL_TIPS: &str = "Serial ports without hardware:\n\
    - Network serial port (all systems, no driver): set the port to \"rfc2217:127.0.0.1:4001\" (Choose > \
      Network serial port) and open rfc2217://127.0.0.1:4001 in your application. Works with pyserial \
      (serial_for_url) and other serial libraries that support RFC 2217. Baud rate and other settings the \
      application sets are checked against the device's.\n\
    - Linux / macOS: \"virtual\" creates a real-looking port (e.g. /dev/pts/3), shown in the status once \
      started. On Windows \"virtual\" becomes a network serial port on a free local port.\n\
    - Applications that can only open a COM port: two USB-serial adapters connected by a null-modem cable.";

pub const REFERENCE: &str = r#"TEXT MESSAGES
  {name}            value of a data field
  {name:spec}       formatted:  [<|>][+][0][width][.decimals][d|f|x|X|b]
                    +08.2 -> +0012.50     05 -> 00042     04X -> 00FF
  {{  }}            literal braces
  \r \n \t \xNN     special characters (as typed in the forms)
  {@xor8(1..-1)}    checksum as 2 hex digits (here: between $ and *)
  {@len}            length in digits

BINARY MESSAGES (parts, in order)
  Fixed bytes       02  /  A0 01 FF
  Fixed text        OK\r\n
  Field value       as text, hex string, 8/16/32-bit integers (big or
                    little endian), 32-bit float, packed BCD
  Length            number of bytes after it, in 1/2/4 bytes or digits;
                    or of a range: 3..-2 = from byte 3 to 2 before the end
  Checksum          sum8 xor8 lrc8 crc16_modbus crc16_mcrf4xx
                    crc16_ccitt crc16_xmodem crc32
                    covers everything before it, or a range:
                    1..   skip the first byte
                    1..-1 also stop one byte before the checksum

DATA FIELDS
  Fixed value, list, random number, counter, random hex, EAN-13,
  weight on a scale (+ <name>_stable), depends on another field,
  date/time, CSV column

REPLY RULES
  Text  Q\r\n          Hex  01 03          Regex  (?s-u)\x01\x03.{6}
  Anything             answers every received chunk

The full reference with the text (TOML) form of every option is in
docs/profiles.md of the project."#;
