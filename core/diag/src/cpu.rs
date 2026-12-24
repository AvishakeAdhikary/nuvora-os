//! The same object detection on the processor, for when the NPU cannot be used. Much slower, same answers.
use crate::npu::{Found, SIZE, find};
use anyhow::{Context, Result, bail};
use std::time::Instant;
use tract_onnx::prelude::*;

type Plan = std::sync::Arc<TypedRunnableModel>;
pub struct Cpu(Plan);
impl Cpu {
    pub fn open(model: &str) -> Result<Cpu> {
        let m = tract_onnx::onnx()
            .model_for_path(model)
            .with_context(|| format!("cannot read {model}"))?
            .with_input_fact(0, f32::fact([1, 3, SIZE, SIZE]).into())?
            .into_optimized()?
            .into_runnable()?;
        if m.model().outputs.len() != 9 {
            bail!("the model has {} outputs instead of 9", m.model().outputs.len());
        }
        Ok(Cpu(m))
    }
    pub fn detect(&mut self, img: &image::RgbImage) -> Result<(Vec<Found>, f64)> {
        find(img, |rgb| {
            let t = Instant::now();
            let x = tract_ndarray::Array4::from_shape_fn((1, 3, SIZE, SIZE), |(_, c, y, x)| rgb[(y * SIZE + x) * 3 + c] as f32 / 255.0);
            let r = self.0.run(tvec!(x.into_tensor().into()))?;
            let grids = r.iter().map(|o| (o.shape()[2], o.shape()[3])).collect();
            let out = r.iter().map(|o| Ok(o.to_plain_array_view::<f32>()?.iter().copied().collect())).collect::<Result<_>>()?;
            Ok((out, grids, t.elapsed().as_secs_f64() * 1000.0))
        })
    }
}
