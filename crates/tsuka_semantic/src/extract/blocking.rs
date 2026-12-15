use tsrs_ast::{self as ast, Kind, Node, Symbol};
use tsrs_core::P;

use super::{Extractor, declared_in_libs, location};
use crate::facts::BlockingCall;

const NODE_BLOCKING: &[(&str, &[&str], &str, &str)] = &[
    // node:fs (heavy I/O; existsSync and cheap statSync/accessSync/realpathSync intentionally omitted)
    ("readFileSync", &["fs", "node:fs"], "fs.readFileSync", "fs/promises.readFile"),
    ("writeFileSync", &["fs", "node:fs"], "fs.writeFileSync", "fs/promises.writeFile"),
    ("appendFileSync", &["fs", "node:fs"], "fs.appendFileSync", "fs/promises.appendFile"),
    ("copyFileSync", &["fs", "node:fs"], "fs.copyFileSync", "fs/promises.copyFile"),
    ("readdirSync", &["fs", "node:fs"], "fs.readdirSync", "fs/promises.readdir"),
    ("rmSync", &["fs", "node:fs"], "fs.rmSync", "fs/promises.rm"),
    ("rmdirSync", &["fs", "node:fs"], "fs.rmdirSync", "fs/promises.rmdir"),
    ("renameSync", &["fs", "node:fs"], "fs.renameSync", "fs/promises.rename"),
    ("unlinkSync", &["fs", "node:fs"], "fs.unlinkSync", "fs/promises.unlink"),
    // node:child_process
    ("execSync", &["child_process", "node:child_process"], "child_process.execSync", "promisify(exec)"),
    ("execFileSync", &["child_process", "node:child_process"], "child_process.execFileSync", "promisify(execFile)"),
    ("spawnSync", &["child_process", "node:child_process"], "child_process.spawnSync", "spawn"),
    // node:crypto
    ("pbkdf2Sync", &["crypto", "node:crypto"], "crypto.pbkdf2Sync", "promisify(crypto.pbkdf2)"),
    ("scryptSync", &["crypto", "node:crypto"], "crypto.scryptSync", "promisify(crypto.scrypt)"),
    (
        "generateKeyPairSync",
        &["crypto", "node:crypto"],
        "crypto.generateKeyPairSync",
        "promisify(crypto.generateKeyPair)",
    ),
    ("generateKeySync", &["crypto", "node:crypto"], "crypto.generateKeySync", "promisify(crypto.generateKey)"),
    // node:zlib
    ("gzipSync", &["zlib", "node:zlib"], "zlib.gzipSync", "promisify(zlib.gzip)"),
    ("gunzipSync", &["zlib", "node:zlib"], "zlib.gunzipSync", "promisify(zlib.gunzip)"),
    ("deflateSync", &["zlib", "node:zlib"], "zlib.deflateSync", "promisify(zlib.deflate)"),
    ("inflateSync", &["zlib", "node:zlib"], "zlib.inflateSync", "promisify(zlib.inflate)"),
    ("brotliCompressSync", &["zlib", "node:zlib"], "zlib.brotliCompressSync", "promisify(zlib.brotliCompress)"),
    ("brotliDecompressSync", &["zlib", "node:zlib"], "zlib.brotliDecompressSync", "promisify(zlib.brotliDecompress)"),
];

impl Extractor<'_> {
    pub(super) fn blocking_call(&mut self, call: P<Node>) {
        if self.facts.test || self.facts.support || self.facts.generated {
            return;
        }
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        let target = if callee.kind() == Kind::PropertyAccessExpression { callee.name() } else { Some(callee) };
        let Some(target) = target.filter(|name| name.kind() == Kind::Identifier) else {
            return;
        };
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
            at: location(self.root, call),
        });
    }
}

fn classify_blocking(symbol: P<Symbol>) -> Option<(&'static str, &'static str)> {
    let name = symbol.name();
    if name == "wait" && owner_interface(symbol) == Some("Atomics") {
        return Some(("Atomics.wait", "Atomics.waitAsync"));
    }
    for &(fn_name, modules, call_name, async_alt) in NODE_BLOCKING {
        if name == fn_name && declared_in_modules(symbol, modules) {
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

fn declared_in_modules(symbol: P<Symbol>, modules: &[&str]) -> bool {
    symbol.declarations().iter().any(|&decl| {
        let mut cur = decl.parent();
        while let Some(node) = cur {
            if node.kind() == Kind::ModuleDeclaration
                && let Some(name) = node.name()
            {
                let text = name.text();
                if modules.contains(&text) {
                    return true;
                }
            }
            cur = node.parent();
        }
        ast::get_source_file_of_node(decl).is_some_and(|file| {
            let path = file.file_name();
            modules.iter().any(|module| {
                let stem = module.strip_prefix("node:").unwrap_or(module);
                path.ends_with(&format!("/{stem}.d.ts")) || path.ends_with(&format!("/{stem}/index.d.ts"))
            })
        })
    })
}
