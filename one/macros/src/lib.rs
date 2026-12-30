//! `tf!("{n} chansons dans {}", nom)` : comme `format!`, mais le modèle de phrase vient des fichiers
//! de langue. Chaque valeur est mise en forme par le code ; la traduction ne fait que les placer.

use proc_macro::{Literal, Spacing, TokenStream, TokenTree};
use std::fmt::Write;

fn fail(msg: &str) -> TokenStream {
    format!("compile_error!({msg:?})").parse().unwrap()
}

/// Contenu des accolades, dans l'ordre. `{{` et `\u{..}` n'en sont pas.
fn holes(src: &str) -> Vec<String> {
    let c: Vec<char> = src.chars().collect();
    let (mut out, mut i) = (vec![], 0);
    while i < c.len() {
        match c[i] {
            '\\' if c.get(i + 1) == Some(&'u') => i += c[i..].iter().position(|x| *x == '}').unwrap_or(0) + 1,
            '\\' => i += 2,
            '{' if c.get(i + 1) == Some(&'{') => i += 2,
            '{' => {
                let end = c[i..].iter().position(|x| *x == '}').map_or(c.len(), |p| i + p);
                out.push(c[i + 1..end].iter().collect());
                i = end + 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[proc_macro]
pub fn tf(input: TokenStream) -> TokenStream {
    let mut groups: Vec<Vec<TokenTree>> = vec![vec![]];
    for t in input {
        match &t {
            TokenTree::Punct(p) if p.as_char() == ',' => groups.push(vec![]),
            _ => groups.last_mut().unwrap().push(t),
        }
    }
    groups.retain(|g| !g.is_empty());
    let [TokenTree::Literal(text)] = groups.first().map_or(&[][..], |g| &g[..]) else {
        return fail("tf! attend d'abord un texte entre guillemets");
    };
    let (mut named, mut free) = (vec![], vec![]);
    for g in &groups[1..] {
        match &g[..] {
            [TokenTree::Ident(n), TokenTree::Punct(p), rest @ ..] if p.as_char() == '=' && p.spacing() == Spacing::Alone => named.push((n.to_string(), rest.to_vec())),
            _ => free.push(g.clone()),
        }
    }
    let mut vals: Vec<TokenTree> = vec![];
    let mut next = 0;
    let punct = |c: char| TokenTree::Punct(proc_macro::Punct::new(c, Spacing::Alone));
    for hole in holes(&text.to_string()) {
        if hole.contains('$') {
            return fail("tf! ne prend pas de largeur variable : mettez la valeur en forme avant");
        }
        let (name, spec) = hole.split_once(':').map_or((hole.as_str(), String::new()), |(n, s)| (n, format!(":{s}")));
        let value: Vec<TokenTree> = if name.is_empty() {
            next += 1;
            match free.get(next - 1) {
                Some(v) => v.clone(),
                None => return fail("tf! : il manque une valeur"),
            }
        } else if let Ok(i) = name.parse::<usize>() {
            match free.get(i) {
                Some(v) => v.clone(),
                None => return fail("tf! : il manque une valeur"),
            }
        } else if let Some((_, v)) = named.iter().find(|(n, _)| n == name) {
            v.clone()
        } else {
            vec![TokenTree::Ident(proc_macro::Ident::new(name, text.span()))]
        };
        // (texte de l'accolade, format!("{spec}", valeur)),
        let mut fmt = String::from("{");
        let _ = write!(fmt, "{spec}}}");
        let mut args: Vec<TokenTree> = vec![TokenTree::Literal(Literal::string(&fmt)), punct(',')];
        args.extend(value);
        let call: TokenStream = "::std::format!".parse().unwrap();
        let mut pair: Vec<TokenTree> = vec![TokenTree::Literal(Literal::string(&hole)), punct(',')];
        pair.extend(call);
        pair.push(TokenTree::Group(proc_macro::Group::new(proc_macro::Delimiter::Parenthesis, args.into_iter().collect())));
        vals.push(TokenTree::Group(proc_macro::Group::new(proc_macro::Delimiter::Parenthesis, pair.into_iter().collect())));
        vals.push(punct(','));
    }
    if next < free.len() && !holes(&text.to_string()).iter().any(|h| h.starts_with(|c: char| c.is_ascii_digit())) {
        return fail("tf! : une valeur n'est pas utilisée");
    }
    let mut out: Vec<TokenTree> = "crate::i18n::fill".parse::<TokenStream>().unwrap().into_iter().collect();
    let list = TokenTree::Group(proc_macro::Group::new(proc_macro::Delimiter::Bracket, vals.into_iter().collect()));
    let args = [TokenTree::Literal(text.clone()), punct(','), punct('&'), list];
    out.push(TokenTree::Group(proc_macro::Group::new(proc_macro::Delimiter::Parenthesis, args.into_iter().collect())));
    out.into_iter().collect()
}
