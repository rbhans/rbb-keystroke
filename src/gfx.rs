//! The compositor: every `El::effect` slot in the view becomes one rune-fx layer. The slot's
//! mark says which effect, its `effect_data` carries a few numbers, and its presented rect and
//! corner radius are the effect's shape. Same pattern as Rune's showreel example.

use rune::compose::{Compositor, DeviceKey, Frame};
use rune::render::{EffectPhase, EffectSite, KIND_EFFECT};
use rune_fx::*;

use crate::State;

/// A slow mesh gradient in the brand greens behind the header.
pub const MESH: u32 = 1;
/// A breathing halo. Data: [colour].
pub const BREATHE: u32 = 2;
/// A soft glow. Data: [colour, intensity, radius].
pub const GLOW: u32 = 3;
/// One burst of sparkles. Data: [start time, colour].
pub const SPARKLES: u32 = 4;
/// A ripple inside the shape. Data: [start time, colour, x offset from the left edge].
pub const RIPPLE: u32 = 5;
/// Electricity running round the shape. Data: [colour].
pub const ELECTRIC: u32 = 6;
/// Fine film grain.
pub const GRAIN: u32 = 7;

pub const GREEN: f32 = 0.0;
pub const AMBER: f32 = 1.0;
const COLORS: [u32; 2] = [0x6d9b7f, 0xd9805f];

fn col(i: f32) -> Rgb {
    rgb(COLORS[(i.max(0.0) as usize).min(COLORS.len() - 1)])
}

/// An effect slot for the compositor: `kind` is one of the constants above.
pub fn fx(kind: u32, data: [f32; 4]) -> rune::El {
    rune::effect(kind).effect_data(data)
}

fn layer(kind: u32, d: [f32; 4], [x, y, w, h]: [f32; 4], radius: f32, t: f32) -> Option<FxLayer> {
    let shape = Shape::rounded(x, y, w, h, radius);
    let fx = match kind {
        MESH => Fx::fill(MeshGradientParams {
            colors: Stops::hex(&[0x181818, 0x26473a, 0x1b211e, 0x315c45, 0x161716]),
            drift: 0.14,
            speed: 0.12,
            sharpness: 1.3,
            warp: 0.4,
            ..MeshGradientParams::dusk()
        }),
        BREATHE => Fx::pulse(PulseParams { style: PulseStyle::Breathe, color: col(d[0]), period: 2.8, reach: 9.0, intensity: 0.9, ..Default::default() }),
        GLOW => Fx::glow(GlowParams { style: GlowStyle::Soft, color: col(d[0]), intensity: d[1], radius: d[2], ..Default::default() }),
        SPARKLES => Fx::sparkles(SparkleParams { burst: Some(d[0]), count: 10, size: 7.0, color: col(d[1]), margin: 4.0, ..Default::default() }),
        RIPPLE => {
            let at = [x + d[2], y + h / 2.0];
            Fx::pulse(PulseParams { style: PulseStyle::Ripple { at }, color: col(d[1]), t0: d[0], duration: 0.9, intensity: 0.55, ..Default::default() })
        }
        ELECTRIC => Fx::electric(ElectricParams { intensity: 0.9, amplitude: 3.0, glow: 5.0, color: col(d[0]), ..ElectricParams::default() }),
        GRAIN => Fx::grain(GrainParams { amount: 0.035, fps: 12.0, ..Default::default() }),
        _ => return None,
    };
    Some(fx.on(shape).at(t))
}

struct FxCache {
    device_key: DeviceKey,
    format: wgpu::TextureFormat,
    fx: FxRenderer,
}

#[derive(Default)]
pub struct Gfx {
    fx: Option<FxCache>,
}

impl Compositor<State> for Gfx {
    // The header gradient, the status halo and the grain move slowly the whole time the window
    // is open (paced by `ambient_fps` in main.rs). A closed window draws nothing.
    fn animating(&self) -> bool {
        true
    }

    fn release_gpu(&mut self) {
        self.fx = None;
    }

    fn render(&mut self, f: &mut Frame<'_, State>) {
        let (device, queue, size) = (f.device, f.queue, f.size);
        let t = f.rt.t as f32;
        let marks = &f.rt.marks;
        let mut at: Vec<u32> = Vec::new();
        let mut layers: Vec<FxLayer> = Vec::new();
        let mut placements: Vec<FxSlot> = Vec::new();
        for (n, i) in f.rt.instances.iter().enumerate() {
            if i.params[1] != KIND_EFFECT {
                continue;
            }
            let kind = marks.get(n).copied().unwrap_or(0) & 0xff;
            let k = i.params[3];
            let [x, y, w, h] = i.rect.map(|v| v / k);
            let r = i.radii.iter().fold(0.0f32, |a, v| a.max(v.abs())) / k;
            let Some(l) = layer(kind, i.uv, [x, y, w, h], r, t) else { continue };
            at.push(n as u32);
            layers.push(l);
            placements.push(FxSlot::default().scale(k).clip(i.clip, i.fade));
        }
        let device_key = f.device_key();
        if self.fx.as_ref().is_none_or(|c| c.device_key != device_key || c.format != f.format) {
            self.fx = None;
            let mut fx = FxRenderer::new(device, f.format, FxOptions { dither: true });
            fx.add_format(device, wgpu::TextureFormat::Rgba16Float);
            self.fx = Some(FxCache { device_key, format: f.format, fx });
        }
        let fx = &mut self.fx.as_mut().unwrap().fx;
        fx.set_srgb_blend(f.srgb_blend());
        fx.prepare_with_encoder(
            device,
            queue,
            f.encoder,
            &FxFrame { viewport: [size.0, size.1], scale: 1.0, layers: &layers, backdrop: None, sources: &[] },
            &placements,
        );
        let clear = f.rt.clear_color();
        f.ui.prepare(device, queue, &mut f.rt.text.atlas, &f.rt.instances, size);
        f.ui.draw_with_backdrop(f.encoder, f.target, clear, &mut |phase, s: &EffectSite<'_>| {
            let Some(k) = at.iter().position(|n| *n == s.index) else { return };
            match phase {
                EffectPhase::Backdrop(enc) => {
                    if let Some(bd) = s.backdrop {
                        fx.blur_backdrop(device, queue, enc, bd, k);
                    }
                }
                EffectPhase::Draw(pass) => fx.draw_layer_in(pass, s.format, s.origin, k),
            }
        });
    }
}
