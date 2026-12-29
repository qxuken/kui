//! The UI atlas is append-only within an epoch. Send a slot on first use.
//! On repack, keep the previous page as a source for exact glyph copies.
use super::invalid;
use kui_core::{
    atlas::{GlyphAtlas, MAX_ATLAS_SIZE},
    display::{DisplayList, FragmentImage, QuadKind},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, io, sync::Arc};

type Area = [u32; 4];
const LIMIT: usize = 64 << 20;
#[derive(Serialize, Deserialize)]
enum Pixels {
    Rgba(Vec<u8>),
    Mask(Vec<u8>),
    Previous(u32, u32),
}

#[derive(Serialize, Deserialize)]
pub(super) struct Upload {
    size: u32,
    reset: bool,
    regions: Vec<(Area, Pixels)>,
}

#[derive(Default)]
pub(super) struct Cache {
    page: Option<(u64, u64)>,
    slots: HashMap<Area, Arc<[u8]>>,
    bytes: usize,
}

fn len([x, y, w, h]: Area, size: u32) -> io::Result<usize> {
    if x > size || y > size || w > size - x || h > size - y || w == 0 || h == 0 {
        return Err(invalid("invalid atlas region"));
    }
    Ok((w * h * 4) as usize)
}

fn crop(a: &GlyphAtlas, area @ [x, y, w, h]: Area) -> io::Result<Vec<u8>> {
    let mut data = Vec::with_capacity(len(area, a.size)?);
    for row in y..y + h {
        let start = ((row * a.size + x) * 4) as usize;
        data.extend_from_slice(&a.pixels[start..start + (w * 4) as usize]);
    }
    Ok(data)
}

impl Cache {
    pub fn record(&mut self, dl: &DisplayList, a: &GlyphAtlas) -> io::Result<Option<Upload>> {
        let page = (a.id(), a.epoch);
        let reset = self.page != Some(page);
        let mut previous = HashMap::new();
        if reset {
            for (uv, bytes) in self.slots.drain() {
                previous.insert(bytes, uv);
            }
            self.page = Some(page);
            self.bytes = 0;
        }
        let mut regions = Vec::new();
        let quads = dl
            .quads
            .iter()
            .filter(|q| {
                matches!(
                    q.kind,
                    QuadKind::GlyphMask
                        | QuadKind::GlyphSubpixel
                        | QuadKind::GlyphColor
                        | QuadKind::Image
                )
            })
            .map(|q| q.uv);
        let fragments = dl.fragments.iter().filter_map(|f| match f.image {
            FragmentImage::Atlas(uv) => Some(uv),
            _ => None,
        });
        for uv in quads.chain(fragments) {
            if self.slots.contains_key(&uv) {
                continue;
            }
            self.bytes += len(uv, a.size)?;
            if self.bytes > LIMIT {
                return Err(invalid("atlas budget exceeded"));
            }
            let data = crop(a, uv)?;
            let pixels = if let Some(&[x, y, w, h]) = previous.get(data.as_slice())
                && [w, h] == [uv[2], uv[3]]
            {
                Pixels::Previous(x, y)
            } else if data
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3] == [255, 255, 255])
            {
                Pixels::Mask(data.iter().skip(3).step_by(4).copied().collect())
            } else {
                Pixels::Rgba(data.clone())
            };
            regions.push((uv, pixels));
            self.slots.insert(uv, data.into());
        }
        Ok((reset || !regions.is_empty()).then_some(Upload {
            size: a.size,
            reset,
            regions,
        }))
    }
}

impl Upload {
    pub fn apply(self, atlas: &mut GlyphAtlas, first: bool) -> io::Result<()> {
        if !(1..=MAX_ATLAS_SIZE).contains(&self.size)
            || (!self.reset && (first || self.size != atlas.size))
        {
            return Err(invalid("invalid atlas base"));
        }
        let mut replacement = self.reset.then(|| GlyphAtlas::with_size(self.size));
        let mut left = LIMIT;
        for (area @ [x, y, w, h], pixels) in self.regions {
            let n = len(area, self.size)?;
            left = left
                .checked_sub(n)
                .ok_or_else(|| invalid("atlas upload too large"))?;
            let bytes = match pixels {
                Pixels::Previous(px, py) if self.reset && !first => crop(atlas, [px, py, w, h])?,
                Pixels::Rgba(bytes) if bytes.len() == n => bytes,
                Pixels::Mask(bytes) if bytes.len() == n / 4 => {
                    let mut rgba = vec![255; n];
                    for (p, a) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(bytes) {
                        p[3] = a;
                    }
                    rgba
                }
                _ => return Err(invalid("invalid atlas pixels")),
            };
            let dst = replacement.as_mut().unwrap_or(atlas);
            for (row, src) in bytes.chunks_exact((w * 4) as usize).enumerate() {
                let at = (((row as u32 + y) * self.size + x) * 4) as usize;
                dst.pixels[at..at + src.len()].copy_from_slice(src);
            }
        }
        if let Some(new) = replacement {
            *atlas = new
        }
        atlas.dirty = true;
        atlas.rev += 1;
        Ok(())
    }
}
