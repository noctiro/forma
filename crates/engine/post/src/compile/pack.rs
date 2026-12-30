//! Vanilla post chain and game resource emission.
use super::{Compiled, Key, Plan, PreparedPass, asset_name};
use forma_assets::PackAssets;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

impl Compiled {
    /// Emit only the assets used by the game.
    /// # Errors
    /// Returns asset path conflicts and encoding failures.
    pub fn write_pack(&self, assets: &mut PackAssets) -> io::Result<()> {
        let mut pack = Pack {
            assets,
            emitted: BTreeSet::new(),
        };
        for (id, plan) in &self.plans {
            pack.effect(id, plan)?;
        }
        Ok(())
    }
}
fn blit(input: &str, output: &str, linear: bool) -> Value {
    json!({
        "vertex_shader":"minecraft:core/screentriangle", "fragment_shader":"minecraft:post/blit",
        "inputs":[{"sampler_name":"In", "target":input, "bilinear":linear}], "output":output,
        "uniforms":{"BlitConfig":[{"name":"ColorModulate","type":"vec4","value":[1.0,1.0,1.0,1.0]}]}
    })
}

fn descriptor(size: Option<[u16; 2]>) -> Value {
    size.map_or_else(|| json!({}), |[w, h]| json!({"width":w,"height":h}))
}

struct Pack<'a> {
    assets: &'a mut PackAssets,
    emitted: BTreeSet<String>,
}

impl Pack<'_> {
    fn effect(&mut self, id: &str, plan: &Plan) -> io::Result<()> {
        let (ns, path) = id
            .split_once(':')
            .ok_or_else(|| io::Error::other("invalid effect ID"))?;
        let passes = &plan.passes;
        let history: BTreeSet<_> = passes
            .iter()
            .flat_map(|p| &p.pass.inputs)
            .filter_map(|b| {
                if let Key::History(i) = b.input {
                    Some(i)
                } else {
                    None
                }
            })
            .collect();
        for tex in plan.textures.values() {
            let file = format!("textures/effect/{}.png", tex.name);
            if self.emitted.insert(format!("{ns}:{file}")) {
                let [w, h] = tex.size;
                let mut png = Vec::new();
                let mut encoder = png::Encoder::new(&mut png, w.into(), h.into());
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                encoder.write_header()?.write_image_data(&tex.rgba)?;
                self.assets.insert(ns, &file, png)?;
            }
        }
        let mut targets = BTreeMap::new();
        let mut commands = Vec::new();

        let mut outputs: Vec<String> = Vec::new();
        let mut copies = Vec::new();
        let mut pixels = 0u64;
        let mut persistent = 0u64;
        let count = passes.len();
        let extent = |size: Option<[u16; 2]>| {
            let [w, h] = size.unwrap_or([1920, 1080]);
            u64::from(w) * u64::from(h)
        };
        for (i, PreparedPass { pass, game, .. }) in passes.iter().enumerate() {
            let vertex = "minecraft:core/screentriangle";
            let fragment = asset_name(&Sha1::digest(game.as_bytes()));
            let file = format!("shaders/post/{fragment}.fsh");
            if self.emitted.insert(format!("{ns}:{file}")) {
                self.assets.insert(ns, &file, game.as_bytes().to_vec())?;
            }
            let mut inputs = Vec::new();
            let mut reads_main = false;

            for binding in &pass.inputs {
                let mut input = json!({"sampler_name":binding.name, "bilinear":binding.linear});
                match &binding.input {
                    Key::Source | Key::Depth => {
                        input["target"] = json!("minecraft:main");
                        reads_main = true;
                        if binding.input == Key::Depth {
                            input["use_depth_buffer"] = json!(true);
                        }
                    }
                    Key::Output(i) => input["target"] = json!(outputs[*i]),
                    Key::History(i) => input["target"] = json!(format!("history_{i}")),
                    Key::Texture(i) => {
                        let tex = &plan.textures[i];
                        let [width, height] = tex.size;
                        input["location"] = json!(format!("{ns}:{}", tex.name));
                        input["width"] = json!(width);
                        input["height"] = json!(height);
                    }
                }
                inputs.push(input);
            }
            let direct =
                i + 1 == count && !reads_main && pass.size.is_none() && !history.contains(&i);
            let output = if direct {
                "minecraft:main".into()
            } else {
                format!("pass_{i}")
            };
            if !direct {
                targets.insert(output.clone(), descriptor(pass.size));
            }
            pixels += extent(pass.size);
            commands.push(json!({ "vertex_shader":vertex, "fragment_shader":format!("{ns}:post/{fragment}"), "inputs":inputs,"output":output }));
            if history.contains(&i) {
                let key = format!("history_{i}");
                let mut desc = descriptor(pass.size);
                desc["persistent"] = json!(true);
                if targets.insert(key.clone(), desc).is_some() {
                    return Err(io::Error::other("ambiguous history target"));
                }
                copies.push(blit(&output, &key, false));
                persistent += extent(pass.size) * 4;
                pixels += extent(pass.size);
            }
            if i + 1 == count && !direct {
                commands.push(blit(&output, "minecraft:main", pass.size.is_some()));
                pixels += extent(None);
            }
            outputs.push(output);
        }
        // All reads of the previous frame precede every history write.
        commands.extend(copies);
        let temporary: u64 = passes
            .iter()
            .zip(&outputs)
            .filter(|(_, target)| *target != "minecraft:main")
            .map(|(p, _)| extent(p.pass.size) * 4)
            .sum();
        let sizes = passes
            .iter()
            .map(|p| {
                p.pass
                    .size
                    .map_or_else(|| "full".into(), |[w, h]| format!("{w}x{h}"))
            })
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "Post {id}  [{}]  {} draws, {pixels} output pixels at 1080p, RGBA8 {temporary} transient + {persistent} history bytes",
            sizes,
            commands.len()
        );
        // Keep the ZIP stable when the final application enables preserve_order.
        // Pass and sampler order are significant and stay in arrays.
        let mut json = json!({"targets":targets,"passes":commands});
        json.sort_all_objects();
        self.assets.insert(
            ns,
            &format!("post_effect/{path}.json"),
            serde_json::to_vec(&json)?,
        )?;

        Ok(())
    }
}
