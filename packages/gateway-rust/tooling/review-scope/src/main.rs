// Parse source as data. Never load modules, expand macros or compile reviewed code.
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use syn::{ImplItem, Item};

fn identifiers(tokens: TokenStream, names: &mut BTreeSet<String>) {
    for token in tokens {
        match token {
            TokenTree::Group(g) => identifiers(g.stream(), names),
            TokenTree::Ident(i) => {
                names.insert(i.to_string());
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct References(BTreeSet<String>);

impl<'ast> syn::visit::Visit<'ast> for References {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        use syn::visit::visit_path;
        if let Some(first) = path.segments.first() {
            self.0.insert(first.ident.to_string());
            if matches!(first.ident.to_string().as_str(), "self" | "Self") {
                if let Some(last) = path.segments.last() {
                    self.0.insert(last.ident.to_string());
                }
            }
        }
        visit_path(self, path);
    }
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.0.insert(call.method.to_string());
        syn::visit::visit_expr_method_call(self, call);
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        identifiers(mac.tokens.clone(), &mut self.0);
        syn::visit::visit_macro(self, mac);
    }
}

fn main() {
    let source: String = std::io::read_to_string(std::io::stdin()).unwrap();
    let Ok(file) = syn::parse_file(&source) else {
        println!("null");
        return;
    };
    let mut parts = BTreeMap::<String, Vec<(String, BTreeSet<String>)>>::new();
    let mut add = |name: String, tokens: TokenStream| {
        let mut refs = References::default();
        if let Ok(item) = syn::parse2::<Item>(tokens.clone()) {
            syn::visit::Visit::visit_item(&mut refs, &item);
        } else {
            identifiers(tokens.clone(), &mut refs.0);
        }
        parts
            .entry(name)
            .or_default()
            .push((tokens.to_string(), refs.0));
    };
    for attr in file.attrs {
        add(String::new(), attr.into_token_stream());
    }
    for mut item in file.items {
        let name = match &mut item {
            Item::Fn(f) => f.sig.ident.to_string(),
            Item::Trait(t) => t.ident.to_string(),
            Item::Struct(s) => s.ident.to_string(),
            Item::Enum(e) => e.ident.to_string(),
            Item::Impl(i) if i.trait_.is_none() => {
                let members = std::mem::take(&mut i.items);
                for member in members {
                    if let ImplItem::Fn(f) = member {
                        let mut method = i.clone();
                        let name = f.sig.ident.to_string();
                        method.items.push(ImplItem::Fn(f));
                        add(name, method.into_token_stream());
                    } else {
                        i.items.push(member);
                    }
                }
                if i.items.is_empty() {
                    continue;
                }
                String::new()
            }
            Item::Impl(i) => match i.self_ty.as_ref() {
                syn::Type::Path(t) => t.path.segments.last().unwrap().ident.to_string(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        add(name, item.into_token_stream());
    }
    println!("{}", serde_json::to_string(&parts).unwrap());
}
