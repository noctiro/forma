//! Verify the bytes a client receives independently of the pack writer.
use super::*;

fn commands() -> Result<serde_json::Map<String, Value>> {
    let mut result = serde_json::Map::new();
    for sign in [1_i32, -1] {
        let mut cp = if sign > 0 { 0xe000 } else { 0xe07d };
        for shift in [0, 5, 10, 15, 20] {
            let max = if shift == 20 { 1 } else { 31 };
            for digit in 1..=max {
                let ch = char::from_u32(cp).context("invalid command")?;
                result.insert(ch.to_string(), Value::from(sign * (digit << shift)));
                cp += 1;
            }
        }
    }
    for (i, cp) in (0xe0fb..=0xe0ff).enumerate() {
        let ch = char::from_u32(cp).context("invalid fraction")?;
        result.insert(ch.to_string(), Value::from(0.5_f64.powi(i as i32 + 1)));
    }
    Ok(result)
}

/// Check the shipped font providers against the companion asset index.
/// # Errors
/// Rejects missing commands, changed advances, and reordered or missing fallbacks.
pub fn verify_pack(archive: &Path, index: impl Read) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Index {
        text_format: String,
        #[serde(deserialize_with = "serde::Deserialize::deserialize")]
        native_fonts: NativeFonts,
    }
    let index: Index = serde_json::from_reader(index)?;
    ensure!(
        index.text_format == forma_projection::native_metrics::TEXT_FORMAT,
        "incompatible native font version"
    );
    let mut zip = ZipArchive::new(fs::File::open(archive)?)?;
    let mut font = |name: &str| -> Result<Value> {
        // Generated pack paths must match the bytes written by Forma exactly.
        let path = format!("assets/forma/font/{name}.json");
        let entry = zip
            .get_by_raw_name(path.as_bytes())
            .with_context(|| format!("missing font provider {path}"))?;
        Ok(serde_json::from_slice(&read(entry)?)?)
    };
    let mut advances = commands()?;
    for name in ["spaces", "ui"] {
        if name == "ui" {
            for delta in index.native_fonts.corrections() {
                let code =
                    char::from_u32((0x104000 + delta) as u32).context("invalid correction")?;
                advances.insert(code.to_string(), Value::from(f64::from(delta) / 65536.));
            }
        }
        let expected = serde_json::json!({"type":"space","advances":advances});
        let data = font(name)?;
        let list = data["providers"].as_array().context("missing providers")?;
        ensure!(
            list.first() == Some(&expected) && (name == "ui" || list.len() == 1),
            "invalid {name} positioning commands"
        );
    }
    for (uniform, name) in [(false, "native"), (true, "uniform")] {
        let mut ids = vec!["forma:spaces"];
        ids.extend(index.native_fonts.reference(uniform));
        ids.push("minecraft:include/space");
        if !uniform {
            ids.push("minecraft:include/default");
        }
        ids.push("minecraft:include/unifont");
        let refs: Vec<_> = ids
            .into_iter()
            .map(|id| serde_json::json!({"type":"reference","id":id}))
            .collect();
        ensure!(
            font(name)?["providers"] == Value::Array(refs),
            "incorrect provider order in {name}"
        );
    }
    Ok(())
}
