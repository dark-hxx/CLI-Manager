pub(crate) use super::super::portable_data_dir as default_data_dir;
pub(crate) const GIT_FALLBACK: &[&str] = &[];

#[test]
fn portable_storage_follows_the_program_not_the_working_directory() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    assert_eq!(default_data_dir()?, exe.parent().unwrap().join("data"));
    Ok(())
}
