use crate::{Error, PageId};
use forma_model::{FormField, FormValue, FormValues, NativeForm};
use pumpkin_nbt::{
    Nbt,
    compound::NbtCompound,
    deserializer::{NbtReadHelper, NbtReadHelperJava},
    tag::NbtTag,
};
use std::{collections::BTreeMap, io::Cursor};

#[derive(Clone)]
pub struct FormDialog<Action> {
    form: NativeForm,
    submit: Action,
    cancel: Action,
}

impl<Action> FormDialog<Action> {
    pub fn new(form: NativeForm, submit: Action, cancel: Action) -> Result<Self, Error> {
        form.validate()?;
        Ok(Self {
            form,
            submit,
            cancel,
        })
    }

    pub(crate) fn map<B>(self, mut f: impl FnMut(Action) -> B) -> FormDialog<B> {
        FormDialog {
            form: self.form,
            submit: f(self.submit),
            cancel: f(self.cancel),
        }
    }

    pub(super) fn dialog(&self, id: PageId) -> NbtCompound {
        let mut inputs = Vec::with_capacity(self.form.fields.len());
        let width = i32::from(self.form.width);
        for field in &self.form.fields {
            let mut tag = NbtCompound::new();
            match field {
                FormField::Text {
                    key,
                    label,
                    initial,
                    max_length,
                    multiline,
                } => {
                    tag.put("type", "minecraft:text");
                    tag.put_string("key", key.clone());
                    tag.put_string("label", label.clone());
                    tag.put_string("initial", initial.clone());
                    tag.put_int("width", width);
                    tag.put_int("max_length", (*max_length).into());
                    if *multiline {
                        let mut ml = NbtCompound::new();
                        ml.put_int("height", 64);
                        tag.put_compound("multiline", ml);
                    }
                }
                FormField::Toggle {
                    key,
                    label,
                    initial,
                } => {
                    tag.put("type", "minecraft:boolean");
                    tag.put_string("key", key.clone());
                    tag.put_string("label", label.clone());
                    tag.put_bool("initial", *initial);
                }
                FormField::Range {
                    key,
                    label,
                    min,
                    max,
                    step,
                    initial,
                } => {
                    tag.put("type", "minecraft:number_range");
                    tag.put_string("key", key.clone());
                    tag.put_string("label", label.clone());
                    tag.put_int("width", width);
                    tag.put_float("start", min.to_f32());
                    tag.put_float("end", max.to_f32());
                    tag.put_float("step", step.to_f32());
                    tag.put_float("initial", initial.to_f32());
                }
                FormField::Choice {
                    key,
                    label,
                    options,
                    initial,
                } => {
                    tag.put("type", "minecraft:single_option");
                    tag.put_string("key", key.clone());
                    tag.put_string("label", label.clone());
                    tag.put_int("width", width);
                    let entries: Vec<NbtTag> = options
                        .iter()
                        .enumerate()
                        .map(|(idx, text)| {
                            let mut entry = NbtCompound::new();
                            entry.put_string("id", idx.to_string());
                            entry.put_string("display", text.clone());
                            if idx == *initial {
                                entry.put_bool("initial", true);
                            }
                            entry.into()
                        })
                        .collect();
                    tag.put_list("options", entries);
                }
            }
            inputs.push(tag.into());
        }

        let button = |index: usize, label: &str, kind: &str| {
            let mut action = NbtCompound::new();
            action.put("type", kind);
            action.put_string("id", id.dialog_action(index));
            let mut button = NbtCompound::new();
            button.put_string("label", label.to_owned());
            button.put_compound("action", action);
            button
        };
        let mut dialog = NbtCompound::new();
        dialog.put("type", "minecraft:multi_action");
        dialog.put_string("title", self.form.title.clone());
        dialog.put_bool("pause", false);
        dialog.put_bool("can_close_with_escape", true);
        dialog.put("after_action", "none");
        dialog.put_list("inputs", inputs);
        dialog.put_int("columns", 1);
        dialog.put_list(
            "actions",
            vec![button(0, &self.form.submit_label, "minecraft:dynamic/custom").into()],
        );
        dialog.put_compound(
            "exit_action",
            button(1, &self.form.cancel_label, "minecraft:custom"),
        );
        dialog
    }

    fn decode_payload(&self, payload: &[u8]) -> Option<FormValues> {
        if payload.len() > 32 * 4096 {
            return None;
        }
        let mut reader = NbtReadHelperJava::new(Cursor::new(payload));
        let nbt = Nbt::read_unnamed(&mut reader).ok()?;
        if reader.reader().position() != payload.len() as u64 {
            return None;
        }
        let compound = nbt.root_tag;
        if compound.child_tags.len() != self.form.fields.len() {
            return None;
        }
        let mut values = BTreeMap::new();
        for field in &self.form.fields {
            let key = field.key().to_owned();
            let parsed = match field {
                FormField::Text { .. } => FormValue::Text(compound.get_string(&key)?.to_owned()),
                FormField::Toggle { .. } => match compound.get_byte(&key)? {
                    0 => FormValue::Bool(false),
                    1 => FormValue::Bool(true),
                    _ => return None,
                },
                FormField::Range { .. } => FormValue::Number(compound.get_float(&key)?),
                FormField::Choice { .. } => {
                    FormValue::Choice(compound.get_string(&key)?.parse().ok()?)
                }
            };
            values.insert(key, parsed);
        }
        let values = FormValues(values);
        self.form.validate_values(&values).ok()?;
        Some(values)
    }
}

impl<Action: Clone> FormDialog<Action> {
    pub(super) fn response(
        &self,
        index: usize,
        payload: Option<&[u8]>,
    ) -> Result<(Action, Option<FormValues>), Error> {
        match (index, payload) {
            (0, Some(bytes)) => {
                let values = self
                    .decode_payload(bytes)
                    .ok_or(Error::InvalidInput("invalid form submission"))?;
                Ok((self.submit.clone(), Some(values)))
            }
            (1, None) => Ok((self.cancel.clone(), None)),
            _ => Err(Error::Expired),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_field_form_encodes_all_input_types_and_decodes_response() {
        let form = NativeForm::new("Guild Settings")
            .text("name", "Name", "Alpha", 16)
            .toggle("public", "Public", true)
            .range("tax", "Tax %", 0.0, 25.0, 0.5, 5.0)
            .choice("region", "Region", ["Asia", "Europe", "Americas"], 1);
        let dialog_spec = FormDialog::new(form, 10_u8, 11).unwrap();
        let nbt = dialog_spec.dialog(PageId(4));
        assert_eq!(nbt.get_list("inputs").unwrap().len(), 4);
        assert_eq!(
            nbt.get_compound("exit_action")
                .unwrap()
                .get_compound("action")
                .unwrap()
                .get_string("id"),
            Some("forma:menu/4/1")
        );

        let mut resp = NbtCompound::new();
        resp.put("name", "你好🌱");
        resp.put_bool("public", false);
        resp.put_float("tax", 12.5);
        resp.put("region", "2");
        let mut unexpected = resp.clone();
        unexpected.put("extra", "ignored");
        let extra = Nbt::new(String::new(), unexpected).write_unnamed();
        assert!(dialog_spec.response(0, Some(&extra)).is_err());
        let bytes = Nbt::new(String::new(), resp).write_unnamed();

        let (action, values) = dialog_spec.response(0, Some(&bytes)).unwrap();
        assert_eq!(action, 10);
        let values = values.unwrap();
        assert_eq!(values.text("name").unwrap(), "你好🌱");
        assert!(!values.bool("public").unwrap());
        assert_eq!(values.number("tax").unwrap(), 12.5);
        assert_eq!(values.choice("region").unwrap(), 2);

        assert_eq!(dialog_spec.response(1, None).unwrap(), (11, None));
        assert!(dialog_spec.response(1, Some(&bytes)).is_err());

        let mut trailing = bytes.to_vec();
        trailing.push(0);
        assert!(dialog_spec.response(0, Some(&trailing)).is_err());
    }
}
