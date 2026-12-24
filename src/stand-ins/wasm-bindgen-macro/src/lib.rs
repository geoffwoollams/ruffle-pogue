//! `#[wasm_bindgen]` where there is no browser: what is offered to a page stays as it is, and what is wanted of one answers that
//! it isn't there (`wasm_bindgen::Absent`).

use proc_macro::TokenStream;
use quote::quote;
use syn::{ForeignItem, Item, ItemForeignMod, ReturnType};

#[proc_macro_attribute]
pub fn wasm_bindgen(_: TokenStream, item: TokenStream) -> TokenStream {
    let Ok(Item::ForeignMod(ItemForeignMod { items, .. })) = syn::parse::<Item>(item.clone()) else { return item };
    let mut out = proc_macro2::TokenStream::new();
    for item in items {
        match item {
            ForeignItem::Fn(function) => {
                let (vis, sig) = (&function.vis, &function.sig);
                let name = sig.ident.to_string();
                let answer = match &sig.output {
                    ReturnType::Default => quote!(()),
                    ReturnType::Type(_, kind) => quote!(#kind),
                };
                out.extend(quote! {
                    #[allow(non_snake_case, unused_variables, dead_code)]
                    #vis #sig { <#answer as ::wasm_bindgen::Absent>::absent(#name) }
                });
            }
            other => out.extend(syn::Error::new_spanned(other, "only functions are stood in for").to_compile_error()),
        }
    }
    out.into()
}
