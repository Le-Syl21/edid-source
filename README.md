# edid-source

Read the raw EDID of every connected display, on Linux, Windows and macOS.

This crate only fetches the bytes. Decoding them is a parser's job, and
[piaf](https://crates.io/crates/piaf) does it well; it is deliberately free of
I/O, so something has to hand it the bytes. That is all this crate does.

```rust
let library = piaf::ExtensionLibrary::with_standard_handlers();
for display in edid_source::connected_displays()? {
    let parsed = piaf::parse_edid(&display.edid, &library)?;
    let caps = piaf::capabilities_from_edid(&parsed, &library);
    println!("{}: {:?}", display.connector, caps.display_name);
}
```

## Where the bytes come from

| Platform | Source | Identifies the display by |
|----------|--------|---------------------------|
| Linux | `/sys/class/drm/<card>-<connector>/edid`, connectors whose `status` is `connected` | DRM card and connector (`card1`, `DP-1`) |
| Windows | the `EDID` value in the device key of each monitor SetupAPI reports present | device instance ID, and the GDI name (`\\.\DISPLAY1`) when the monitor is on the desktop |
| macOS, Intel | `IODisplayEDID` of each `IODisplayConnect` (public IOKit) | the `CGDirectDisplayID` whose vendor, product and serial match |
| macOS, Apple silicon | `IOAVServiceCopyEDID` on each external `DCPAVServiceProxy` | as above |

Things worth knowing:

- **The registry remembers old monitors.** On Windows, walking
  `HKLM\SYSTEM\CurrentControlSet\Enum\DISPLAY` returns the EDID of every
  monitor ever plugged in. This crate asks SetupAPI for the present ones.
- **The GDI name needs a desktop.** Windows only maps monitors to
  `\\.\DISPLAYn` for a process in an interactive session. Started from a
  service or over SSH, `gdi_device` is `None`; the EDID is still there.
- **Apple silicon uses private API.** There is no public way to the EDID on
  Apple silicon. `IOAVServiceCopyEDID` is what Wine, RetroArch, BetterDisplay
  and Lunar use. It is looked up at run time, so if a macOS release drops it
  the list comes back empty instead of the program failing to load. The
  built-in screen of an Apple silicon laptop has no EDID this way and is not
  listed.
- **The bytes are returned as the OS holds them.** Some drivers keep fewer
  extension blocks than the base block declares. Nothing is trimmed or
  repaired here; that is the parser's call.

## Tested on

- Linux: unit tests on a fake sysfs tree. The same sysfs reading has run
  for months in PinReady on a cabinet with DisplayPort, HDMI and DVI panels.
- Windows 11 VM: four virtual displays (Virtual Display Driver), read and
  matched to `\\.\DISPLAY2`…`\\.\DISPLAY5`. GitHub's Windows runner: its
  Hyper-V monitor, matched to `\\.\DISPLAY1`.
- macOS Intel (GitHub runner): the virtual display's EDID through
  `IODisplayEDID`, matched to its `CGDirectDisplayID`.
- macOS Apple silicon: builds and runs on the GitHub runner, which has no
  external display; the `IOAVServiceCopyEDID` path is not yet checked
  against a real monitor.

## License

MPL-2.0, like piaf.
