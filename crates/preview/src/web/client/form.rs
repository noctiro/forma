//! Keep browser inputs mounted until a different form is presented. Read their
//! actual values on submit so autofill and native form editing work as expected.
use super::{Request, Ui, element};
use forma_model::{FormField, FormValue, FormValues};
use leptos::prelude::*;
use web_sys::{HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement};

#[component]
pub(super) fn Fields(ui: Ui) -> impl IntoView {
    let window = Memo::new(move |_| {
        if ui.delivery.get().isolated() {
            return None;
        }
        ui.snapshot.with(|s| s.form.as_ref().map(|_| s.window_id()))
    });
    let finish = move |submit| {
        if !ui.delivery.get_untracked().ready() || ui.submitting.get_untracked() {
            return;
        }
        let snapshot = ui.snapshot.get_untracked();
        let Some(form) = &snapshot.form else { return };
        let generation = snapshot.generation;
        let request = if submit {
            let Some(values) = read_values(form) else {
                ui.error.set(Some("Could not read the form fields".into()));
                return;
            };
            Request::Submit { generation, values }
        } else {
            Request::Cancel { generation }
        };
        ui.submitting.set(true);
        ui.input(request);
    };
    let mount_form = move |window| {
        ui.snapshot.with_untracked(|s| s.form.clone()).map(|mut form| {
            if let Some((_, values)) = ui.drafts.write_value().remove(&window) {
                restore(&mut form, values);
            }
            view! {
                <form lang=move ||ui.snapshot.with(|s|s.locale.clone()) dir=move ||ui.snapshot.with(|s|s.direction.clone()) aria-labelledby="form-title"
                    on:submit=move |e| { e.prevent_default(); finish(true); }
                    on:keydown=move |e| {
                        if e.key() == "Escape" && !e.is_composing() { e.prevent_default(); finish(false); }
                    }>
                    <h2 id="form-title">{form.title}</h2>
                    {form.fields.into_iter().enumerate().map(|(i, field)| field_view("form", i, field)).collect_view()}
                    <button type="submit" disabled=move || ui.submitting.get()>{form.submit_label}</button>
                    <button type="button" disabled=move || ui.submitting.get() on:click=move |_| finish(false)>{form.cancel_label}</button>
                </form>
            }
        })
    };
    view! {
        <For each=move || window.get() key=|id| *id children=mount_form/>
    }
}

/// Show the inactive login's saved draft without registering form actions.
#[component]
pub(super) fn PeerFields(ui: Ui) -> impl IntoView {
    let window = Memo::new(move |_| {
        ui.snapshot.with(|s| {
            let peer = s.peer.as_ref()?;
            peer.form.as_ref().map(|_| peer.window_id())
        })
    });
    let mount = move |window| {
        ui.snapshot.with_untracked(|s|{
            let peer=s.peer.as_ref()?;
            let mut form=peer.form.clone()?;
            if let Some((_,values))=ui.drafts.with_value(|d|d.get(&window).cloned()) {
                restore(&mut form,values);
            }
            Some(view! {
                <form lang=peer.locale.clone() dir=peer.direction.clone() inert=true>
                    <h2>{form.title}</h2>
                    {form.fields.into_iter().enumerate().map(|(i,field)|field_view("peer-form",i,field)).collect_view()}
                    <button type="button">{form.submit_label}</button>
                    <button type="button">{form.cancel_label}</button>
                </form>
            })
        })
    };
    view! { <For each=move || window.get() key=|id| *id children=mount/> }
}

pub(super) fn save_draft(ui: Ui, current: &super::data::Snapshot) {
    if let Some(values) = current.form.as_ref().and_then(read_values) {
        ui.drafts
            .write_value()
            .insert(current.window_id(), (current.player, values));
    }
}

fn read_values(form: &forma_model::NativeForm) -> Option<FormValues> {
    form.fields
        .iter()
        .enumerate()
        .map(|(i, field)| read(i, field).map(|value| (field.key().to_owned(), value)))
        .collect::<Option<_>>()
        .map(FormValues)
}

fn restore(form: &mut forma_model::NativeForm, mut values: FormValues) {
    for field in &mut form.fields {
        match (values.0.remove(field.key()), field) {
            (Some(FormValue::Text(v)), FormField::Text { initial, .. }) => *initial = v,
            (Some(FormValue::Bool(v)), FormField::Toggle { initial, .. }) => *initial = v,
            (Some(FormValue::Number(v)), FormField::Range { initial, .. }) => {
                *initial = forma_model::Fx::from_f32(v)
            }
            (Some(FormValue::Choice(v)), FormField::Choice { initial, .. }) => *initial = v,
            _ => {}
        }
    }
}

fn read(index: usize, field: &FormField) -> Option<FormValue> {
    let id = format!("form-field-{index}");
    Some(match field {
        FormField::Text {
            multiline: true, ..
        } => FormValue::Text(element::<HtmlTextAreaElement>(&id)?.value()),
        FormField::Text { .. } => FormValue::Text(element::<HtmlInputElement>(&id)?.value()),
        FormField::Toggle { .. } => FormValue::Bool(element::<HtmlInputElement>(&id)?.checked()),
        FormField::Range { .. } => {
            FormValue::Number(element::<HtmlInputElement>(&id)?.value_as_number() as f32)
        }
        FormField::Choice { .. } => {
            FormValue::Choice(element::<HtmlSelectElement>(&id)?.value().parse().ok()?)
        }
    })
}

fn field_view(prefix: &str, index: usize, field: FormField) -> AnyView {
    let id = format!("{prefix}-field-{index}");
    match field {
        FormField::Toggle { key, label, initial } => view! {
            <div class="form-toggle">
                <input type="checkbox" id=id.clone() name=key prop:checked=initial/>
                <label for=id>{label}</label>
            </div>
        }.into_any(),
        FormField::Text { key, label, initial, multiline, max_length } => view! {
            <div class="form-field">
                <label for=id.clone()>{label}</label>
                {if multiline {
                    view! { <textarea dir="auto" id=id name=key maxlength=max_length prop:value=initial></textarea> }.into_any()
                } else {
                    view! { <input dir="auto" type="text" id=id name=key maxlength=max_length prop:value=initial/> }.into_any()
                }}
            </div>
        }.into_any(),
        FormField::Choice { key, label, initial, options } => view! {
            <div class="form-field">
                <label for=id.clone()>{label}</label>
                <select id=id name=key>
                    {options.into_iter().enumerate().map(|(i, text)| view! {
                        <option value=i selected=i == initial>{text}</option>
                    }).collect_view()}
                </select>
            </div>
        }.into_any(),
        FormField::Range { key, label, initial, min, max, step } => {
            let value = RwSignal::new(initial.to_f32().to_string());
            view! {
                <div class="form-field">
                    <label for=id.clone()>{label}</label>
                    <input type="range" id=id.clone() name=key min=min.to_f32() max=max.to_f32()
                        step=step.to_f32() prop:value=initial.to_f32() on:input=move |e| value.set(event_target_value(&e))/>
                    <output for=id>{move || value.get()}</output>
                </div>
            }.into_any()
        }
    }
}
