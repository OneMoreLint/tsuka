use tsrs_ast::{self as ast, Kind, Node, Symbol};
use tsrs_core::P;

use super::{Extractor, declared_in_libs};
use crate::facts::BlockingCall;

const NODE_BLOCKING: &[(&str, &str, &str, &str)] = &[
    // node:fs (heavy I/O; existsSync and cheap statSync/accessSync/realpathSync intentionally omitted)
    ("readFileSync", "fs", "fs.readFileSync", "fs/promises.readFile"),
    ("writeFileSync", "fs", "fs.writeFileSync", "fs/promises.writeFile"),
    ("appendFileSync", "fs", "fs.appendFileSync", "fs/promises.appendFile"),
    ("copyFileSync", "fs", "fs.copyFileSync", "fs/promises.copyFile"),
    ("readdirSync", "fs", "fs.readdirSync", "fs/promises.readdir"),
    ("rmSync", "fs", "fs.rmSync", "fs/promises.rm"),
    ("rmdirSync", "fs", "fs.rmdirSync", "fs/promises.rmdir"),
    ("renameSync", "fs", "fs.renameSync", "fs/promises.rename"),
    ("unlinkSync", "fs", "fs.unlinkSync", "fs/promises.unlink"),
    // node:child_process
    ("execSync", "child_process", "child_process.execSync", "promisify(exec)"),
    ("execFileSync", "child_process", "child_process.execFileSync", "promisify(execFile)"),
    ("spawnSync", "child_process", "child_process.spawnSync", "spawn"),
    // node:crypto
    ("pbkdf2Sync", "crypto", "crypto.pbkdf2Sync", "promisify(crypto.pbkdf2)"),
    ("scryptSync", "crypto", "crypto.scryptSync", "promisify(crypto.scrypt)"),
    ("generateKeyPairSync", "crypto", "crypto.generateKeyPairSync", "promisify(crypto.generateKeyPair)"),
    ("generateKeySync", "crypto", "crypto.generateKeySync", "promisify(crypto.generateKey)"),
    // node:zlib
    ("gzipSync", "zlib", "zlib.gzipSync", "promisify(zlib.gzip)"),
    ("gunzipSync", "zlib", "zlib.gunzipSync", "promisify(zlib.gunzip)"),
    ("deflateSync", "zlib", "zlib.deflateSync", "promisify(zlib.deflate)"),
    ("inflateSync", "zlib", "zlib.inflateSync", "promisify(zlib.inflate)"),
    ("brotliCompressSync", "zlib", "zlib.brotliCompressSync", "promisify(zlib.brotliCompress)"),
    ("brotliDecompressSync", "zlib", "zlib.brotliDecompressSync", "promisify(zlib.brotliDecompress)"),
];

// korsai-ignore[impl-away-from-type]: this module adds the extractor's methods for one topic
impl Extractor<'_> {
    pub(super) fn blocking_call(&mut self, call: P<Node>) {
        if !self.is_production() {
            return;
        }
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        let target = if callee.kind() == Kind::PropertyAccessExpression { callee.name() } else { Some(callee) };
        let Some(target) = target.filter(|name| name.kind() == Kind::Identifier) else {
            return;
        };
        if !self.has_aliased_import {
            let text = target.text();
            if text != "wait" && !NODE_BLOCKING.iter().any(|&(fn_name, ..)| fn_name == text) {
                return;
            }
        }
        let Some(symbol) = self.resolve(target).filter(|&symbol| declared_in_libs(symbol)) else {
            return;
        };
        let Some((call_name, async_alt)) = classify_blocking(symbol) else {
            return;
        };
        self.facts.blocking_calls.push(BlockingCall {
            from: self.enclosing.clone(),
            from_at: self.enclosing_at.clone(),
            in_async: self.in_async,
            call: call_name,
            async_alt,
            at: self.loc(call),
        });
    }
}

fn classify_blocking(symbol: P<Symbol>) -> Option<(&'static str, &'static str)> {
    let name = symbol.name();
    if name == "wait" && owner_interface(symbol) == Some("Atomics") {
        return Some(("Atomics.wait", "Atomics.waitAsync"));
    }
    for &(fn_name, module, call_name, async_alt) in NODE_BLOCKING {
        if name == fn_name && declared_in_module(symbol, module) {
            return Some((call_name, async_alt));
        }
    }
    None
}

fn owner_interface(symbol: P<Symbol>) -> Option<&'static str> {
    symbol
        .declarations()
        .first()
        .and_then(|&decl| decl.parent())
        .and_then(|parent| parent.name())
        .map(|name| name.text())
}

fn declared_in_module(symbol: P<Symbol>, module: &str) -> bool {
    symbol.declarations().iter().any(|&decl| {
        let mut cur = decl.parent();
        while let Some(node) = cur {
            if node.kind() == Kind::ModuleDeclaration
                && let Some(name) = node.name()
            {
                let text = name.text();
                if text == module || text.strip_prefix("node:") == Some(module) {
                    return true;
                }
            }
            cur = node.parent();
        }
        ast::get_source_file_of_node(decl).is_some_and(|file| {
            let path = file.file_name();
            path.ends_with(&format!("/{module}.d.ts")) || path.ends_with(&format!("/{module}/index.d.ts"))
        })
    })
}
