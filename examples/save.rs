use rvpacker_txt_rs_lib::{
    EngineType, Error,
    save::{dump, get_save_summary},
};

fn main() -> Result<(), Error> {
    // For an existing .rpgsave file, pass its bytes directly to get_save_summary.
    let save = dump(r#"{"map":{"_mapId":7},"party":{"_gold":125}}"#);
    let summary = get_save_summary(save.as_bytes(), EngineType::MVMZ, None)?;

    assert_eq!((summary.map_id, summary.gold), (7, 125));
    println!("Map {} with {} gold", summary.map_id, summary.gold);
    Ok(())
}
