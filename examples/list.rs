//! List the connected displays and decode each EDID with piaf.

fn main() -> Result<(), edid_source::Error> {
    let library = piaf::ExtensionLibrary::with_standard_handlers();
    for display in edid_source::connected_displays()? {
        print!("{}: {} bytes", display.connector, display.edid.len());
        match piaf::parse_edid(&display.edid, &library) {
            Ok(parsed) => {
                let caps = piaf::capabilities_from_edid(&parsed, &library);
                let name = caps.display_name.as_ref().map(ToString::to_string);
                let preferred = caps
                    .preferred_timing
                    .as_ref()
                    .map(|m| format!("{}x{}", m.width, m.height));
                println!(
                    ", {} {}, preferred {}",
                    caps.manufacturer
                        .map(|m| String::from_utf8_lossy(&m.0).into_owned())
                        .unwrap_or_default(),
                    name.as_deref().unwrap_or("(no name)"),
                    preferred.as_deref().unwrap_or("?"),
                );
            }
            Err(e) => println!(", piaf could not parse it: {e:?}"),
        }
    }
    Ok(())
}
