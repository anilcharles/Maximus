//! What `#[derive(Event)]` and `#[tuning]` write. Games get both from `maximus::prelude`, and need
//! no other crate for them.

use proc_macro::TokenStream;
use quote::quote;
use syn::{DeriveInput, Fields, ItemStruct, parse_macro_input};

/// Lets systems send and read a type with `EventWriter` and `EventReader`.
#[proc_macro_derive(Event)]
pub fn event(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;
    let (generics, arguments, conditions) = input.generics.split_for_impl();
    quote! {
        impl #generics ::maximus::bevy_ecs::message::Message for #name #arguments #conditions {}
        impl #generics ::maximus::prelude::Event for #name #arguments #conditions {}
    }
    .into()
}

/// Makes a struct that `Game::tuning` fills from a text file.
#[proc_macro_attribute]
pub fn tuning(arguments: TokenStream, input: TokenStream) -> TokenStream {
    if !arguments.is_empty() {
        let text = "write only #[tuning]: the file is named in Game::tuning(\"assets/file.toml\")";
        return syn::Error::new(span_of(arguments), text)
            .to_compile_error()
            .into();
    }
    let input = parse_macro_input!(input as ItemStruct);
    if !matches!(input.fields, Fields::Named(_)) {
        let text = "#[tuning] needs a struct with named fields, such as `struct Balance { speed: f32 }`, \
                    because the names are what the text file sets";
        return syn::Error::new_spanned(&input.ident, text)
            .to_compile_error()
            .into();
    }
    let name = &input.ident;
    let (generics, types, conditions) = input.generics.split_for_impl();
    quote! {
        #[derive(::maximus::bevy_ecs::resource::Resource, ::maximus::serde::Deserialize)]
        #[serde(crate = "::maximus::serde", deny_unknown_fields)]
        #input
        impl #generics ::maximus::prelude::Tuning for #name #types #conditions {}
    }
    .into()
}

fn span_of(tokens: TokenStream) -> proc_macro2::Span {
    let first = tokens.into_iter().next();
    first.map_or_else(proc_macro2::Span::call_site, |token| token.span().into())
}
