use anyhow::Result;

use crate::example::Example;

pub async fn run_distill(example: &mut Example) -> Result<()> {
    let predictions: Vec<_> = example.predictions.iter().collect();

    let expected_patches = predictions
        .into_iter()
        .filter_map(|p| {
            Some((
                p.actual_patch.clone()?,
                p.actual_cursor
                    .as_ref()
                    .and_then(|c| c.editable_region_offset),
            ))
        })
        .collect();

    example
        .spec
        .set_expected_patches_with_cursor_positions(expected_patches);
    example.prompt = None;
    example.predictions = Vec::new();
    example.score = Vec::new();
    Ok(())
}
