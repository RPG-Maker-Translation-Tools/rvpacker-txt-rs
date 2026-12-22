use rvpacker_txt_rs_lib::serde::{export_json, import_json};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let rows = "<!>ID<#>1\nExit<#>Salida<#>";
    let json = export_json(rows)?;
    println!("{json}");

    let mut entries: serde_json::Value = serde_json::from_str(&json)?;
    entries[1]["translations"][1] = "Salir".into();

    let edited = import_json(&serde_json::to_string(&entries)?)?;
    assert_eq!(edited, "<!>ID<#>1\nExit<#>Salida<#>Salir");
    println!("{edited}");
    Ok(())
}
