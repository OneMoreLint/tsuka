use tsrs_ast::{self as ast, Kind, Node, Symbol};
use tsrs_core::P;

use super::{Extractor, declared_in_libs, member_or_ident, owner_name};
use crate::facts::BlockingCall;

struct BlockingSpec {
    fn_name: &'static str,
    module: &'static str,
    call_name: &'static str,
    async_alt: &'static str,
}

const NODE_BLOCKING: &[BlockingSpec] = &[
    // node:fs (heavy I/O; existsSync and cheap statSync/accessSync/realpathSync intentionally omitted)
    BlockingSpec {
        fn_name: "readFileSync",
        module: "fs",
        call_name: "fs.readFileSync",
        async_alt: "fs/promises.readFile",
    },
    BlockingSpec {
        fn_name: "writeFileSync",
        module: "fs",
        call_name: "fs.writeFileSync",
        async_alt: "fs/promises.writeFile",
    },
    BlockingSpec {
        fn_name: "appendFileSync",
        module: "fs",
        call_name: "fs.appendFileSync",
        async_alt: "fs/promises.appendFile",
    },
    BlockingSpec {
        fn_name: "copyFileSync",
        module: "fs",
        call_name: "fs.copyFileSync",
        async_alt: "fs/promises.copyFile",
    },
    BlockingSpec {
        fn_name: "readdirSync",
        module: "fs",
        call_name: "fs.readdirSync",
        async_alt: "fs/promises.readdir",
    },
    BlockingSpec { fn_name: "rmSync", module: "fs", call_name: "fs.rmSync", async_alt: "fs/promises.rm" },
    BlockingSpec { fn_name: "rmdirSync", module: "fs", call_name: "fs.rmdirSync", async_alt: "fs/promises.rmdir" },
    BlockingSpec { fn_name: "renameSync", module: "fs", call_name: "fs.renameSync", async_alt: "fs/promises.rename" },
    BlockingSpec { fn_name: "unlinkSync", module: "fs", call_name: "fs.unlinkSync", async_alt: "fs/promises.unlink" },
    // node:child_process
    BlockingSpec {
        fn_name: "execSync",
        module: "child_process",
        call_name: "child_process.execSync",
        async_alt: "promisify(exec)",
    },
    BlockingSpec {
        fn_name: "execFileSync",
        module: "child_process",
        call_name: "child_process.execFileSync",
        async_alt: "promisify(execFile)",
    },
    BlockingSpec {
        fn_name: "spawnSync",
        module: "child_process",
        call_name: "child_process.spawnSync",
        async_alt: "spawn",
    },
    // node:crypto
    BlockingSpec {
        fn_name: "pbkdf2Sync",
        module: "crypto",
        call_name: "crypto.pbkdf2Sync",
        async_alt: "promisify(crypto.pbkdf2)",
    },
    BlockingSpec {
        fn_name: "scryptSync",
        module: "crypto",
        call_name: "crypto.scryptSync",
        async_alt: "promisify(crypto.scrypt)",
    },
    BlockingSpec {
        fn_name: "generateKeyPairSync",
        module: "crypto",
        call_name: "crypto.generateKeyPairSync",
        async_alt: "promisify(crypto.generateKeyPair)",
    },
    BlockingSpec {
        fn_name: "generateKeySync",
        module: "crypto",
        call_name: "crypto.generateKeySync",
        async_alt: "promisify(crypto.generateKey)",
    },
    // node:zlib
    BlockingSpec { fn_name: "gzipSync", module: "zlib", call_name: "zlib.gzipSync", async_alt: "promisify(zlib.gzip)" },
    BlockingSpec {
        fn_name: "gunzipSync",
        module: "zlib",
        call_name: "zlib.gunzipSync",
        async_alt: "promisify(zlib.gunzip)",
    },
    BlockingSpec {
        fn_name: "deflateSync",
        module: "zlib",
        call_name: "zlib.deflateSync",
        async_alt: "promisify(zlib.deflate)",
    },
    BlockingSpec {
        fn_name: "inflateSync",
        module: "zlib",
        call_name: "zlib.inflateSync",
        async_alt: "promisify(zlib.inflate)",
    },
    BlockingSpec {
        fn_name: "brotliCompressSync",
        module: "zlib",
        call_name: "zlib.brotliCompressSync",
        async_alt: "promisify(zlib.brotliCompress)",
    },
    BlockingSpec {
        fn_name: "brotliDecompressSync",
        module: "zlib",
        call_name: "zlib.brotliDecompressSync",
        async_alt: "promisify(zlib.brotliDecompress)",
    },
];

impl Extractor<'_> {
    pub(super) fn blocking_call(&mut self, call: P<Node>) {
        if self.enclosing.is_none() {
            return;
        }
        let Some(target) = call.expression().and_then(member_or_ident).filter(|name| name.kind() == Kind::Identifier)
        else {
            return;
        };
        if !self.has_aliased_import {
            let text = target.text();
            if text != "wait" && !NODE_BLOCKING.iter().any(|spec| spec.fn_name == text) {
                return;
            }
        }
        let Some(symbol) = self.resolve(target).filter(|&symbol| declared_in_libs(symbol)) else {
            return;
        };
        let Some((call_name, async_alt)) = classify_blocking(symbol) else {
            return;
        };
        let Some((from, from_at)) = self.enclosing.clone() else {
            return;
        };
        self.facts.blocking_calls.push(BlockingCall {
            from,
            from_at,
            in_async: self.in_async,
            call: call_name,
            async_alt,
            at: self.loc(call),
        });
    }
}

fn classify_blocking(symbol: P<Symbol>) -> Option<(&'static str, &'static str)> {
    let name = symbol.name();
    if name == "wait" && owner_name(symbol) == Some("Atomics") {
        return Some(("Atomics.wait", "Atomics.waitAsync"));
    }
    for spec in NODE_BLOCKING {
        if name == spec.fn_name && declared_in_module(symbol, spec.module) {
            return Some((spec.call_name, spec.async_alt));
        }
    }
    None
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
        ast::get_source_file_of_node(decl).is_some_and(|file| ends_with_module_dts(file.file_name(), module))
    })
}

fn ends_with_module_dts(path: &str, module: &str) -> bool {
    let Some(stem) = path.strip_suffix(".d.ts") else {
        return false;
    };
    let stem = stem.strip_suffix("/index").unwrap_or(stem);
    stem.strip_suffix(module).is_some_and(|prefix| prefix.ends_with('/'))
}

#[cfg(test)]
mod tests {
    use super::ends_with_module_dts;

    #[test]
    fn matches_module_dts_without_allocating() {
        assert!(ends_with_module_dts("/node_modules/@types/node/fs.d.ts", "fs"));
        assert!(ends_with_module_dts("/node_modules/@types/node/fs/index.d.ts", "fs"));
        assert!(!ends_with_module_dts("/node_modules/@types/node/myfs.d.ts", "fs"));
        assert!(!ends_with_module_dts("/node_modules/@types/node/fs/index/index.d.ts", "fs"));
        assert!(!ends_with_module_dts("fs.d.ts", "fs"));
    }
}
