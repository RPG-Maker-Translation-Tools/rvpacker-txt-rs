use rvpacker_txt_rs_lib::{
    EngineType, Error,
    core::entity::{
        PathSegment::{Index, Key},
        get_entity_values,
    },
};

fn main() -> Result<(), Error> {
    let actors = br#"[null, {"name":"Ada","nickname":"Ace"}]"#;
    let fields = get_entity_values(
        actors,
        EngineType::MVMZ,
        None,
        &[Index(1)],
        &[Key("name"), Key("nickname")],
    )?;

    assert_eq!(fields, ["Ada", "Ace"]);
    println!("{} ({})", fields[0], fields[1]);
    Ok(())
}
