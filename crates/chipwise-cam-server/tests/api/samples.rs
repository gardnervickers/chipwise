use crate::common::*;

#[tokio::test]
async fn overlapping_imports_are_accepted_and_each_job_finishes() {
    let block = include_bytes!("../../../../cam/fixtures/coupons/tall-block.step");
    let (block, cube) = tokio::join!(Job::upload_step("tall-block.step", block), Job::cube());
    assert_ne!(block.id, cube.id);
    let (block_plan, cube_plan) = tokio::join!(block.plan(1), cube.plan(1));
    assert_eq!(block_plan["file"]["name"], "tall-block.step");
    assert_eq!(cube_plan["file"]["name"], "test-cube.step");
    for plan in [&block_plan, &cube_plan] {
        assert_eq!(plan["programEmpty"], false, "{}", plan["file"]);
    }
}
