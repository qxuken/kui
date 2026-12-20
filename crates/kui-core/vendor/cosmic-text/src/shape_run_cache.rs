// Modified for kui to embed this source as a private module.
// Modified for kui to include run direction in the shaping cache key.
#[cfg(any())]
use alloc::{string::String, vec::Vec};
use core::ops::Range;

use crate::cosmic_text::{AttrsOwned, HashMap, ShapeGlyph};

/// Key for caching shape runs.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct ShapeRunKey {
    pub text: String,
    pub default_attrs: AttrsOwned,
    pub attrs_spans: Vec<(Range<usize>, AttrsOwned)>,
    pub rtl: bool,
}

// Short, uniformly styled words share the style part of their key.
// Include the byte length (embedded NULs matter) and direction, so a
// word lookup is lossless even for mixed scripts. Longer runs and
// words with spans keep the full key.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct Word([u8; 16]);

impl ShapeRunKey {
    fn word(&self) -> Option<Word> {
        if !self.attrs_spans.is_empty() || self.text.len() > 15 {
            return None;
        }
        let mut bytes = [0; 16];
        bytes[..self.text.len()].copy_from_slice(self.text.as_bytes());
        bytes[15] = self.text.len() as u8 | (u8::from(self.rtl) << 7);
        Some(Word(bytes))
    }
}

type Runs<K> = HashMap<K, (u64, Vec<ShapeGlyph>)>;

// Kui caches whole layouts. Keep short words across layouts, but only
// the most recent long run. Adjacent caret queries often share that run,
// while typing would otherwise retain a full glyph array for each prefix.
const SHORT_RUN_BYTES: usize = 64;
// A single outlier must not leave an arbitrarily large scratch array.
const MAX_RECENT_GLYPHS: usize = 4096;

/// A helper structure for caching shape runs.
#[derive(Clone, Default)]
pub struct ShapeRunCache {
    recent: Option<(ShapeRunKey, Vec<ShapeGlyph>)>,
    // A lookup needs owned key storage only until a hit is known.
    // Keep short strings separate from span storage so a plain word
    // cannot carry an unused allocation into the map on a miss.
    lookup_text: String,
    lookup_spans: Vec<(Range<usize>, AttrsOwned)>,
    age: u64,
    words: HashMap<AttrsOwned, Runs<Word>>,
    cache: Runs<ShapeRunKey>,
}

impl ShapeRunCache {
    pub(super) fn lookup_text(&mut self, word: &str) -> String {
        if word.len() > SHORT_RUN_BYTES {
            return word.to_owned();
        }
        let mut text = core::mem::take(&mut self.lookup_text);
        text.push_str(word);
        text
    }

    pub(super) fn lookup_spans(&mut self) -> Vec<(Range<usize>, AttrsOwned)> {
        let mut spans = core::mem::take(&mut self.lookup_spans);
        spans.reserve_exact(1);
        spans
    }

    pub(super) fn recycle_key(&mut self, mut key: ShapeRunKey) {
        if key.text.capacity() <= SHORT_RUN_BYTES {
            key.text.clear();
            self.lookup_text = key.text;
        }
        if key.attrs_spans.capacity() == 1 {
            key.attrs_spans.clear();
            self.lookup_spans = key.attrs_spans;
        }
    }

    /// Get a matching run, refreshing the age of short words.
    pub fn get(&mut self, key: &ShapeRunKey) -> Option<&Vec<ShapeGlyph>> {
        if key.text.len() > SHORT_RUN_BYTES {
            return self
                .recent
                .as_ref()
                .filter(|(k, _)| k == key)
                .map(|(_, glyphs)| glyphs);
        }
        let (age, glyphs) = if let Some(word) = key.word() {
            self.words.get_mut(&key.default_attrs)?.get_mut(&word)?
        } else {
            self.cache.get_mut(key)?
        };
        *age = self.age;
        Some(glyphs)
    }

    /// On a long-run miss recycle the previous allocation. Short runs
    /// still own their buffers in the word cache.
    pub(super) fn take_buffer(&mut self, key: &ShapeRunKey) -> Vec<ShapeGlyph> {
        if key.text.len() > SHORT_RUN_BYTES
            && let Some((_, mut glyphs)) = self.recent.take()
        {
            glyphs.clear();
            return glyphs;
        }
        Vec::new()
    }

    /// Keep a short word in this age or replace the recent long run.
    pub fn insert(&mut self, key: ShapeRunKey, glyphs: Vec<ShapeGlyph>) {
        if let Some(word) = key.word() {
            self.words
                .entry(key.default_attrs)
                .or_default()
                .insert(word, (self.age, glyphs));
            // Neither part of the stored key needs the lookup string.
            self.lookup_text = key.text;
            self.lookup_text.clear();
        } else if key.text.len() <= SHORT_RUN_BYTES {
            self.cache.insert(key, (self.age, glyphs));
        } else if glyphs.capacity() <= MAX_RECENT_GLYPHS {
            self.recent = Some((key, glyphs));
        }
    }

    /// Remove anything in the cache with an age older than `keep_ages`
    pub fn trim(&mut self, keep_ages: u64) {
        self.recent = None;
        self.words.retain(|_, words| {
            words.retain(|_, (age, _)| *age + keep_ages >= self.age);
            !words.is_empty()
        });
        self.cache
            .retain(|_key, (age, _glyphs)| *age + keep_ages >= self.age);
        // Increase age
        self.age += 1;
    }
}

impl core::fmt::Debug for ShapeRunCache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("ShapeRunCache").finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cosmic_text::Attrs;

    #[test]
    fn inline_words_preserve_complete_keys_and_age_independently() {
        let key = ShapeRunKey {
            text: "ab".into(),
            default_attrs: AttrsOwned::new(&Attrs::new()),
            attrs_spans: Vec::new(),
            rtl: false,
        };
        let mut cache = ShapeRunCache::default();
        cache.insert(key.clone(), Vec::new());
        let mut other = key.clone();
        other.text.push('\0');
        assert!(cache.get(&other).is_none());
        other = key.clone();
        other.rtl = true;
        assert!(cache.get(&other).is_none());
        cache.insert(other.clone(), Vec::new());
        cache.trim(0);
        assert!(cache.get(&key).is_some());
        cache.trim(0);
        assert!(cache.get(&other).is_none());
        assert!(cache.get(&key).is_some());
        other = key.clone();
        other.default_attrs.metadata = 42;
        assert!(cache.get(&other).is_none());
        other = key.clone();
        other.attrs_spans.push((0..1, key.default_attrs.clone()));
        assert!(cache.get(&other).is_none());
        cache.insert(other.clone(), Vec::new());
        assert!(cache.get(&other).is_some());
        other = key;
        other.text = "字".repeat(5);
        assert!(other.word().is_some());
        other.text.push('x');
        assert!(other.word().is_none());
        cache.trim(0);
        cache.trim(0);
        assert!(cache.words.is_empty());
    }
}
