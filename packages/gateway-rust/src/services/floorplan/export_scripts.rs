use std::cell::RefCell;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, TagToken, Token, TokenSink, TokenSinkResult,
    Tokenizer, states::RawKind,
};
use sha2::{Digest, Sha256};

#[derive(Default)]
struct InlineScripts {
    current: RefCell<Option<Sha256>>,
    hashes: RefCell<Vec<String>>,
}

impl InlineScripts {
    fn finish_script(&self) {
        if let Some(script) = self.current.borrow_mut().take() {
            let hash = format!("'sha256-{}'", STANDARD.encode(script.finalize()));
            let mut hashes = self.hashes.borrow_mut();
            if !hashes.contains(&hash) {
                hashes.push(hash);
            }
        }
    }
}

impl TokenSink for InlineScripts {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            TagToken(tag) if tag.kind == StartTag => match tag.name.as_ref() {
                "script" => {
                    if !tag
                        .attrs
                        .iter()
                        .any(|attr| attr.name.local == html5ever::local_name!("src"))
                    {
                        self.current.replace(Some(Sha256::new()));
                    }
                    return TokenSinkResult::RawData(RawKind::ScriptData);
                }
                "title" | "textarea" => return TokenSinkResult::RawData(RawKind::Rcdata),
                "style" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" => {
                    return TokenSinkResult::RawData(RawKind::Rawtext);
                }
                _ => {}
            },
            TagToken(tag) if tag.kind == EndTag && tag.name == html5ever::local_name!("script") => {
                self.finish_script();
            }
            CharacterTokens(text) => {
                if let Some(script) = self.current.borrow_mut().as_mut() {
                    script.update(text.as_bytes());
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

pub(super) fn inline_script_hashes(html: &str) -> Vec<String> {
    let input = BufferQueue::default();
    input.push_back(html.into());
    let tokenizer = Tokenizer::new(InlineScripts::default(), Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.finish_script();
    tokenizer.sink.hashes.into_inner()
}
