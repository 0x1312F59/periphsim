//! Turns a profile into bytes: steps every field generator, then renders a frame.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::Error;
use crate::field::{Ctx, FieldGen};
use crate::frame::Frame;
use crate::profile::Profile;
use crate::value::Value;

pub struct Renderer {
    gens: Vec<FieldGen>,
    frames: IndexMap<String, Frame>,
    rng: StdRng,
}

impl Renderer {
    pub fn new(profile: &Profile) -> Result<Renderer, Error> {
        let mut gens = Vec::new();
        let mut known: HashSet<String> = HashSet::new();
        for (name, spec) in &profile.fields {
            if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return Err(Error::new(format!("field name `{name}`: use letters, digits and `_` only")));
            }
            let g = FieldGen::new(name, spec, profile)?;
            if let Some(dep) = g.depends_on()
                && !known.contains(dep)
            {
                return Err(Error::new(format!(
                    "fields.{name}: `when = \"{dep}\"` must name a field defined above it"
                )));
            }
            known.insert(name.clone());
            known.extend(g.extras());
            gens.push(g);
        }
        let mut frames = IndexMap::new();
        for (name, spec) in &profile.frames {
            let frame = match (&spec.text, &spec.bytes) {
                (Some(t), None) => Frame::text(t, &known),
                (None, Some(b)) => Frame::bytes(b, &known),
                _ => Err(Error::new("set exactly one of `text` or `bytes`")),
            }
            .map_err(|e| Error::new(format!("frames.{name}: {e}")))?;
            frames.insert(name.clone(), frame);
        }
        Ok(Renderer { gens, frames, rng: rand::make_rng() })
    }

    /// Deterministic random numbers (tests).
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.rng = StdRng::seed_from_u64(seed);
        self
    }

    pub fn frame_names(&self) -> impl Iterator<Item = &str> {
        self.frames.keys().map(String::as_str)
    }

    /// Advances all generators once, applies overrides (sticky ones first, then one-shot)
    /// and renders `frame`. Returns the bytes and the values that went into them.
    pub fn render(
        &mut self,
        frame: &str,
        sticky: &HashMap<String, String>,
        oneshot: &HashMap<String, String>,
    ) -> Result<(Vec<u8>, Ctx), Error> {
        let f = self.frames.get(frame).ok_or_else(|| Error::new(format!("unknown frame `{frame}`")))?;
        let mut ctx = Ctx::new();
        for g in &mut self.gens {
            g.step(&mut self.rng, &mut ctx);
            let over = oneshot.get(&g.name).or_else(|| sticky.get(&g.name));
            if let Some(v) = over {
                ctx.insert(g.name.clone(), Value::Str(v.clone()));
            }
        }
        // Sticky overrides of fields that no longer exist are ignored; one-shot ones are typos.
        if let Some(k) = oneshot.keys().find(|k| !ctx.contains_key(*k)) {
            return Err(Error::new(format!("unknown field `{k}`")));
        }
        let bytes = f.render(&ctx)?;
        Ok((bytes, ctx))
    }
}
