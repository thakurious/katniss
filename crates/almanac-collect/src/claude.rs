use crate::Ctx;
use almanac_core::store::RunReport;
pub fn run(_ctx: &Ctx<'_>) -> Result<RunReport, String> {
    Ok(RunReport::default())
}
