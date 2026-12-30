//! Generate borrowed getters and transactional setters for named fields.
use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::collections::{BTreeMap, BTreeSet};
use syn::{
    Data, DeriveInput, Fields, Visibility,
    ext::IdentExt,
    parse_quote,
    visit_mut::{self, VisitMut},
};

fn runtime() -> TokenStream {
    for name in ["forma-runtime", "forma", "forma-pumpkin"] {
        if let Ok(found) = crate_name(name) {
            // Cargo reports the package itself for its library, examples,
            // binaries and doctests. Only the library owns the runtime types.
            let ident = match found {
                FoundCrate::Itself => format_ident!("{}", name.replace('-', "_")),
                FoundCrate::Name(n) => format_ident!("r#{n}"),
            };
            return match name {
                "forma" => quote!(::#ident::runtime),
                "forma-pumpkin" => quote!(::#ident::forma::runtime),
                _ => quote!(::#ident),
            };
        }
    }
    quote!(::forma::runtime)
}

/// Generate typed field constants and read/write extension traits.
///
/// For a public field on `Game`, import `GameRead` and `GameWrite` alongside
/// `Game` outside the defining module. A field named `score` generates the
/// descriptor `Game::SCORE`, getter `score()` and setter `set_score(value)`.
/// If `Game` also has `pub(crate)` fields, their accessors are available
/// inside the crate through `GameReadCrate` and `GameWriteCrate`.
/// Getters that collide with runtime methods, `clone` or standard conversions
/// (`from`, `into`, `try_from`, `try_into`) use a `get_` prefix, as in `get_from()`.
/// A field called `field` has the setter `set_field_value` or `replace_field_value`.
///
/// A `set_` method compares its field with `PartialEq` and returns whether it
/// changed. Use `#[observable(replace)]` to generate an unconditional
/// `replace_` method without this bound.
#[proc_macro_derive(Observable, attributes(observable))]
pub fn observable(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    expand(syn::parse_macro_input!(input as DeriveInput))
        .unwrap_or_else(|e| e.into_compile_error())
        .into()
}

// Fields with different visibility need separate traits. Otherwise a private
// field could be exposed through an accessor for a public sibling.
#[derive(Default)]
struct Accessors {
    getters: TokenStream,
    reads: TokenStream,
    setters: TokenStream,
    writes: TokenStream,
}

// Group by scope so equivalent spellings such as pub(crate) and
// pub(in crate) generate a single pair of traits.
fn scope(visibility: &Visibility) -> String {
    match visibility {
        Visibility::Inherited => "self".into(),
        Visibility::Public(_) => "pub".into(),
        Visibility::Restricted(restricted) => {
            let path = &restricted.path;
            quote!(#path).to_string()
        }
    }
}

// In an extension trait, Self names the reader or transaction. Resolve the
// model's Self references (including Vec<Self>) before moving types there.
struct ModelType {
    path: syn::PathSegment,
    lifetimes: BTreeSet<String>,
}
impl ModelType {
    // Avoid shadowing model parameters and higher-ranked bounds on fields.
    fn fresh(&self, mut lifetime: syn::Lifetime) -> syn::Lifetime {
        while self.lifetimes.contains(&lifetime.ident.to_string()) {
            lifetime.ident = format_ident!("{}_", lifetime.ident);
        }
        lifetime
    }
}
impl VisitMut for ModelType {
    fn visit_lifetime_mut(&mut self, lifetime: &mut syn::Lifetime) {
        self.lifetimes.insert(lifetime.ident.to_string());
    }

    fn visit_path_segment_mut(&mut self, segment: &mut syn::PathSegment) {
        if segment.ident == "Self" {
            segment.clone_from(&self.path);
        } else {
            visit_mut::visit_path_segment_mut(self, segment);
        }
    }
}

fn expand(input: DeriveInput) -> syn::Result<TokenStream> {
    if let Some(attr) = input.attrs.iter().find(|a| a.path().is_ident("observable")) {
        return Err(syn::Error::new_spanned(
            attr,
            "place #[observable(replace)] on an individual field",
        ));
    }
    let Data::Struct(data) = input.data else {
        return Err(syn::Error::new_spanned(
            input.ident,
            "Observable requires a named struct",
        ));
    };
    let Fields::Named(mut fields) = data.fields else {
        return Err(syn::Error::new_spanned(
            input.ident,
            "Observable requires named fields",
        ));
    };
    let api = runtime();
    let model = input.ident;
    let mut generics = input.generics;
    let (_, args, _) = generics.split_for_impl();
    let mut model_type = ModelType {
        path: parse_quote!(#model #args),
        lifetimes: BTreeSet::new(),
    };
    model_type.visit_generics_mut(&mut generics);
    for field in &mut fields.named {
        model_type.visit_type_mut(&mut field.ty);
    }
    let read_lt = model_type.fresh(parse_quote!('__read));
    let tx_lt = model_type.fresh(parse_quote!('__tx));
    let (params, args, clause) = generics.split_for_impl();
    let mut borrowed = generics.clone();
    borrowed.params.insert(0, parse_quote!(#read_lt));
    borrowed
        .make_where_clause()
        .predicates
        .push(parse_quote!(#model #args: #read_lt));
    let (read_params, read_args, read_clause) = borrowed.split_for_impl();
    let mut transaction = borrowed.clone();
    transaction.params.insert(1, parse_quote!(#tx_lt: #read_lt));
    let (tx_params, _, tx_clause) = transaction.split_for_impl();
    let mut groups = BTreeMap::<String, (Visibility, Accessors)>::new();
    let mut methods = BTreeSet::new();
    let mut constants = BTreeSet::new();
    let mut descriptors = TokenStream::new();
    for (index, field) in fields.named.into_iter().enumerate() {
        let Some(key) = field.ident else { continue };
        let mut replace = false;
        for attr in field
            .attrs
            .iter()
            .filter(|a| a.path().is_ident("observable"))
        {
            let options = attr.parse_args_with(
                syn::punctuated::Punctuated::<syn::Ident, syn::Token![,]>::parse_terminated,
            )?;
            if options.is_empty() {
                return Err(syn::Error::new_spanned(
                    attr,
                    "expected #[observable(replace)]",
                ));
            }
            for option in options {
                if option != "replace" {
                    return Err(syn::Error::new_spanned(option, "expected replace"));
                }
                if replace {
                    return Err(syn::Error::new_spanned(option, "duplicate replace option"));
                }
                replace = true;
            }
        }
        let vis = field.vis;
        let ty = field.ty;
        let name = key.unraw().to_string();
        let constant = format_ident!("{}", name.to_uppercase());
        if !constants.insert(constant.to_string()) {
            return Err(syn::Error::new_spanned(
                &key,
                format!("duplicate observable descriptor {constant}"),
            ));
        }
        let getter = match name.as_str() {
            "model" | "field" | "read" | "set" | "edit" | "replace" | "edit_field"
            | "set_field" | "replace_field" | "clone" | "from" | "into" | "try_from"
            | "try_into" => format_ident!("get_{name}"),
            _ => key.clone(),
        };
        let verb = if replace { "replace" } else { "set" };
        let setter = if name == "field" {
            format_ident!("{verb}_field_value")
        } else {
            format_ident!("{verb}_{name}")
        };
        for method in [&getter, &setter] {
            if !methods.insert(method.unraw().to_string()) {
                return Err(syn::Error::new_spanned(
                    &key,
                    format!("duplicate observable accessor {method}, rename one of the fields"),
                ));
            }
        }
        descriptors.extend(quote! {
            #[doc = "Typed field descriptor for use in generic components."]
            #vis const #constant: #api::Field<Self, #ty> =
                #api::Field::new(#index, |s| &s.#key, |s| &mut s.#key);
        });
        let (_, group) = groups
            .entry(scope(&vis))
            .or_insert_with(|| (vis, Accessors::default()));
        group.getters.extend(quote! {
            #[doc = "Borrow this field."]
            fn #getter(self) -> &#read_lt #ty;
        });
        group.reads.extend(quote! {
            fn #getter(self) -> &#read_lt #ty { self.field(#model::#constant) }
        });
        let (doc, signature, write) = if replace {
            (
                "Replace the field without comparing values.",
                quote! { fn #setter(&mut self, value: #ty) },
                quote! { self.replace_field(#model::#constant, value) },
            )
        } else {
            (
                "Return whether the field changed in this call.",
                quote! { fn #setter(&mut self, value: #ty) -> bool where #ty: ::core::cmp::PartialEq },
                quote! { self.set_field(#model::#constant, value) },
            )
        };
        group.setters.extend(quote! { #[doc = #doc] #signature; });
        group.writes.extend(quote! { #signature { #write } });
    }

    let model_name = model.unraw();
    let primary = if groups.contains_key("pub") {
        "pub".to_owned()
    } else {
        scope(&input.vis)
    };
    let mut output = quote! { impl #params #model #args #clause { #descriptors } };
    for (index, (visibility, (vis, group))) in groups.into_iter().enumerate() {
        let suffix = match visibility.as_str() {
            _ if visibility == primary => String::new(),
            "self" => "Private".into(),
            "crate" => "Crate".into(),
            "super" => "Super".into(),
            _ => format!("Restricted{index}"),
        };
        let read = format_ident!("{model_name}Read{suffix}");
        let write = format_ident!("{model_name}Write{suffix}");
        let Accessors {
            getters,
            reads,
            setters,
            writes,
        } = group;
        output.extend(quote! {
            #[doc = "Read observable fields from a declaration or a transaction."]
            #vis trait #read #read_params #read_clause { #getters }
            impl #read_params #read #read_args for #api::Read<#read_lt, #model #args> #read_clause {
                #reads
            }
            impl #tx_params #read #read_args for &#read_lt #api::Transaction<#tx_lt, #model #args> #tx_clause {
                #reads
            }
            #[doc = "Update individual observable fields."]
            #vis trait #write #params #clause { #setters }
            impl #read_params #write #args for #api::Transaction<#read_lt, #model #args> #read_clause {
                #writes
            }
        });
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collisions_are_reported_at_the_field() {
        let err = expand(parse_quote!(
            struct Item {
                model: bool,
                get_model: u8,
            }
        ))
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("duplicate observable accessor get_model")
        );
        let err = expand(parse_quote!(
            struct Item {
                score: u8,
                SCORE: u8,
            }
        ))
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("duplicate observable descriptor SCORE")
        );
    }

    #[test]
    fn invalid_attributes_and_unnamed_fields_are_rejected() {
        for model in [
            parse_quote!(
                struct Tuple(u8);
            ),
            parse_quote!(
                enum Choice {
                    One,
                    Two,
                }
            ),
            parse_quote!(
                struct Item {
                    #[observable(update)]
                    score: u8,
                }
            ),
            parse_quote!(
                struct Item {
                    #[observable(replace, replace)]
                    score: u8,
                }
            ),
            parse_quote!(
                #[observable(replace)]
                struct Item {
                    score: u8,
                }
            ),
            parse_quote!(
                struct Item {
                    #[observable()]
                    score: u8,
                }
            ),
            parse_quote!(
                struct Item {
                    #[observable(replace)]
                    #[observable(replace)]
                    score: u8,
                }
            ),
        ] {
            let tokens = quote!(#model);
            assert!(expand(model).is_err(), "accepted {tokens}");
        }
    }
}
