#![doc = include_str!("../README.md")]
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

mod fit;
pub use fit::GlyphWidths;

/// Standalone ES module for browser UI, including screens shown before Wasm loads.
pub const BROWSER_MODULE: &str = include_str!("../web/i18n.js");

/// Reduce a language preference to its base language, distinguishing Chinese scripts.
/// Explicit script overrides the region. Pass an ordered list of preferences.
pub fn language<'a>(preferences: impl IntoIterator<Item = &'a str>) -> Option<String> {
    preferences.into_iter().find_map(|tag| {
        let lower = tag.to_ascii_lowercase();
        let mut parts = lower.split(['-', '_']);
        let base = parts.next()?;
        if !(2..=3).contains(&base.len())
            || base == "und"
            || !base.bytes().all(|c| c.is_ascii_alphabetic())
        {
            return None;
        }
        let mut extension = false;
        let mut script = None;
        let mut region = None;
        for part in parts {
            if part.is_empty() || part.len() > 8 || !part.bytes().all(|c| c.is_ascii_alphanumeric())
            {
                return None;
            }
            extension |= part.len() == 1;
            if extension {
                continue;
            }
            if part.len() == 4 && script.is_none() {
                script = Some(part);
            }
            if part.len() == 2 && region.is_none() {
                region = Some(part);
            }
        }
        let traditional =
            script.map_or(matches!(region, Some("tw" | "hk" | "mo")), |s| s == "hant");
        Some(
            if base == "zh" && traditional {
                "zh-Hant"
            } else {
                base
            }
            .to_owned(),
        )
    })
}

// 占位符只允许规范的十进制序号。替换值始终作为文本插入，不能递归展开。
fn map_fields(
    template: &str,
    mut field: impl FnMut(usize, &mut String) -> Option<()>,
) -> Option<String> {
    if !template.contains(['{', '}']) {
        return Some(template.to_owned());
    }
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((literal, tail)) = rest.split_once('{') {
        if literal.contains('}') {
            return None;
        }
        output.push_str(literal);
        let (digits, next) = tail.split_once('}')?;
        if !digits.bytes().all(|c| c.is_ascii_digit())
            || (digits.len() > 1 && digits.starts_with('0'))
        {
            return None;
        }
        field(digits.parse().ok()?, &mut output)?;
        rest = next;
    }
    if rest.contains('}') {
        return None;
    }
    output.push_str(rest);
    Some(output)
}

/// Interpolate indexed fields, returning None for invalid or missing fields.
pub fn format(template: &str, args: &[&str]) -> Option<String> {
    map_fields(template, |i, output| {
        output.push_str(args.get(i)?);
        Some(())
    })
}

fn fields(text: &str) -> Option<Vec<usize>> {
    if !text.contains(['{', '}']) {
        return Some(Vec::new());
    }
    let mut ids = Vec::new();
    map_fields(text, |i, _| {
        ids.push(i);
        Some(())
    })?;
    ids.sort_unstable();
    Some(ids)
}

/// A translation may reorder arguments but must keep each occurrence.
pub fn compatible(source: &str, value: &str) -> bool {
    !value.trim().is_empty() && fields(source).is_some_and(|ids| Some(ids) == fields(value))
}

/// A cache can be shared across catalogs. Keys are (language, source template).
pub trait Cache {
    fn get(&self, language: &str, source: &str) -> Option<&str>;
    fn put(&mut self, language: &str, source: &str, translation: &str);
}

/// In-memory cache. Implement [Cache] to supply a different storage policy.
#[derive(Default)]
pub struct MemoryCache(HashMap<String, HashMap<String, String>>);

impl Cache for MemoryCache {
    fn get(&self, language: &str, source: &str) -> Option<&str> {
        self.0.get(language)?.get(source).map(String::as_str)
    }
    fn put(&mut self, language: &str, source: &str, translation: &str) {
        self.0
            .entry(language.into())
            .or_default()
            .insert(source.into(), translation.into());
    }
}

/// One language and an ordered list of unique source templates.
#[derive(Debug)]
pub struct Batch {
    language: String,
    words: Vec<String>,
    id: Arc<()>,
}
impl Batch {
    pub fn language(&self) -> &str {
        &self.language
    }
    pub fn words(&self) -> &[String] {
        &self.words
    }
}

/// One active locale per viewer. Author-supplied terms take priority over the cache.
/// While a batch is in flight, additional lookups are queued for the next batch.
#[cfg_attr(feature = "bevy", derive(bevy_ecs::resource::Resource))]
pub struct Catalog {
    source: String,
    target: String,
    terms: MemoryCache,
    queue: VecDeque<String>,
    pending: HashSet<String>,
    flight: Option<Arc<()>>,
    revision: u64,
}

impl Catalog {
    pub fn new(source: &str, target: &str) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
            terms: MemoryCache::default(),
            queue: VecDeque::new(),
            pending: HashSet::new(),
            flight: None,
            revision: 0,
        }
    }

    pub fn language(&self) -> &str {
        &self.target
    }
    /// Refresh visible labels when this value changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn select(&mut self, language: &str) {
        if self.target == language {
            return;
        }
        self.target = language.into();
        self.queue.clear();
        self.pending.clear();
        self.flight = None;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Register a curated translation. Invalid fields leave the catalog untouched.
    pub fn insert(&mut self, language: &str, source: &str, value: &str) -> bool {
        if !compatible(source, value) {
            return false;
        }
        self.terms.put(language, source, value);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Display the original on a miss and enqueue only the template, never its arguments.
    pub fn render(&mut self, cache: &impl Cache, source: &str, args: &[&str]) -> Option<String> {
        if self.source == self.target {
            return format(source, args);
        }
        if let Some(value) = self.terms.get(&self.target, source) {
            return format(value, args);
        }
        if let Some(value) = cache
            .get(&self.target, source)
            .filter(|v| compatible(source, v))
        {
            return format(value, args);
        }
        let original = format(source, args)?;
        if !source.is_empty() && self.pending.len() < 2048 && self.pending.insert(source.into()) {
            self.queue.push_back(source.into());
        }
        Some(original)
    }

    /// Dispatch up to `limit` misses. Finish a failed request with an empty answer iterator.
    pub fn take(&mut self, limit: usize) -> Option<Batch> {
        if self.flight.is_some() || self.queue.is_empty() || limit == 0 {
            return None;
        }
        let id = Arc::new(());
        self.flight = Some(id.clone());
        Some(Batch {
            id,
            language: self.target.clone(),
            words: self.queue.drain(..limit.min(self.queue.len())).collect(),
        })
    }

    /// Answers follow batch order. A missing or malformed answer can be queried again
    /// on the next render. Returns the number of accepted answers.
    pub fn finish<'a>(
        &mut self,
        cache: &mut impl Cache,
        batch: Batch,
        answers: impl IntoIterator<Item = Option<&'a str>>,
    ) -> usize {
        if !self
            .flight
            .as_ref()
            .is_some_and(|id| Arc::ptr_eq(id, &batch.id))
        {
            return 0;
        }
        self.flight = None;
        let mut answers = answers.into_iter();
        let mut accepted = 0;
        for word in batch.words {
            self.pending.remove(&word);
            if let Some(value) = answers.next().flatten().filter(|v| compatible(&word, v)) {
                cache.put(&self.target, &word, value);
                accepted += 1;
            }
        }
        self.revision = self.revision.wrapping_add(1);
        accepted
    }
}
