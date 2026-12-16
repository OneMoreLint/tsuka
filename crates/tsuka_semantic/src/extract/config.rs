use tsrs_ast::{self as ast, Kind, Node, NodeFlags};
use tsrs_checker::types::TypeFlags;
use tsrs_core::P;

use super::{Extractor, declared_in_libs, is_top_level_var, source_text};
use crate::facts::{ConfigField, ConfigLoad, ConfigType, SymbolKey};

const CONFIG_SUFFIXES: &[&str] = &[
    "Config",
    "Configuration",
    "Settings",
    "Options",
    "Opts",
    "Env",
    "Environment",
    "Args",
    "Arguments",
    "Cli",
    "Flags",
    "Preferences",
    "Prefs",
    "ConfigSchema",
    "SettingsSchema",
    "OptionsSchema",
    "EnvSchema",
];

const ZOD_PARSE_METHODS: &[&str] = &["parse", "safeParse", "parseAsync", "safeParseAsync"];
const STRONG_CONFIG_LOADERS: &[&str] = &["cleanEnv", "cosmiconfig", "cosmiconfigSync", "convict", "dotenv"];

// korsai-ignore[impl-away-from-type]: this module adds the extractor's methods for one topic
impl Extractor<'_> {
    pub(super) fn config_interface(&mut self, interface: P<Node>) {
        if interface.flags().contains(NodeFlags::Ambient)
            || interface.symbol().is_none_or(|sym| sym.declarations().len() != 1)
        {
            return;
        }
        let Some(key) = self.decl_key(interface) else {
            return;
        };
        let fields = self.property_signature_fields(interface.members());
        self.push_config_type(key, fields);
    }

    pub(super) fn config_type_alias(&mut self, alias: P<Node>) {
        if alias.flags().contains(NodeFlags::Ambient) {
            return;
        }
        let Some(body) = alias.as_type_alias_declaration().type_.get() else {
            return;
        };
        let body = ast::skip_type_parentheses(body);
        if body.kind() != Kind::TypeLiteral {
            return;
        }
        let Some(key) = self.decl_key(alias) else {
            return;
        };
        let fields = self.property_signature_fields(body.members());
        self.push_config_type(key, fields);
    }

    pub(super) fn config_class(&mut self, class: P<Node>) {
        if class.flags().contains(NodeFlags::Ambient) || ast::has_decorators(class) {
            return;
        }
        let Some(key) = self.decl_key(class) else {
            return;
        };
        let mut fields = Vec::new();
        for &member in class.members() {
            match member.kind() {
                Kind::PropertyDeclaration => {
                    if !ast::has_decorators(member)
                        && let Some(field) = self.config_field(member)
                    {
                        fields.push(field);
                    }
                }
                Kind::Constructor => {
                    for &param in member.parameters() {
                        if ast::is_parameter_property_declaration(param, member)
                            && let Some(field) = self.config_field(param)
                        {
                            fields.push(field);
                        }
                    }
                }
                _ => {}
            }
        }
        self.push_config_type(key, fields);
    }

    /// Detects module-level `const AppConfigSchema = z.object({ ... })` (including chained `.strict()` / `.partial()`).
    pub(super) fn config_zod_schema(&mut self, declaration: P<Node>) {
        // Explicit `z.ZodType<SomeInterface>` annotations mean parsed values carry `SomeInterface`'s field symbols,
        // not the object literal's property assignments; `config_load_call` tracks `SomeInterface` directly.
        if declaration.type_node().is_some() || !is_top_level_var(declaration) {
            return;
        }
        let Some(init) = declaration.initializer() else {
            return;
        };
        let Some(shape) = self.zod_object_shape(init) else {
            return;
        };
        let Some(key) = self.decl_key(declaration) else {
            return;
        };
        let mut fields = Vec::new();
        for &prop in shape.as_object_literal_expression().properties.nodes() {
            if prop.kind() != Kind::PropertyAssignment {
                continue;
            }
            let Some(name) = prop.name().filter(|n| n.kind() != Kind::ComputedPropertyName) else {
                continue;
            };
            let Some(field_key) = self.decl_key(prop) else {
                continue;
            };
            let nested = prop
                .initializer()
                .and_then(|expr| self.resolve_chained_ident_decl(expr))
                .and_then(|decl| self.decl_key(decl))
                .into_iter()
                .collect();
            fields.push(ConfigField {
                key: field_key,
                at: self.loc(name),
                deprecated: ast::is_deprecated_declaration(prop),
                nested,
            });
        }
        self.push_config_type(key, fields);
    }

    /// Records production calls that load or parse a configuration type (`ConfigSchema.parse(...)`,
    /// `loadConfig<AppConfig>()`, `toml.parse(...)`, `envalid.cleanEnv(...)`, etc.).
    pub(super) fn config_load_call(&mut self, call: P<Node>) {
        if !self.is_production() {
            return;
        }
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        // 1. `ConfigSchema.parse(input)` / `.safeParse(...)`
        if callee.kind() == Kind::PropertyAccessExpression
            && callee.name().is_some_and(|name| ZOD_PARSE_METHODS.contains(&name.text()))
            && let Some(receiver) = callee.expression()
            && let Some(schema_decl) =
                self.resolve_chained_ident_decl(receiver).filter(|d| d.kind() == Kind::VariableDeclaration)
        {
            let strong_source = call.arguments().first().is_some_and(|&arg| is_env_or_config_input(arg));
            if let Some(type_node) = schema_decl.type_node() {
                // `const Schema: z.ZodType<MyConfig> = ...`: load targets `MyConfig`.
                for target in self.type_node_targets(type_node) {
                    self.facts.config_loads.push(ConfigLoad { target, at: self.loc(call), strong_source });
                }
            } else if let Some(target) = self.decl_key(schema_decl) {
                self.facts.config_loads.push(ConfigLoad { target, at: self.loc(call), strong_source });
            }
            return;
        }
        // 2. Generic config/options loader call `loadConfig<AppConfig>(...)`, `hub.opts<HubOptions>()`, etc.
        if !call.type_arguments().is_empty() && is_generic_config_loader(callee) {
            let strong_source = is_strong_loader_callee(callee);
            for &arg in call.type_arguments() {
                for target in self.type_node_targets(arg) {
                    self.facts.config_loads.push(ConfigLoad { target, at: self.loc(call), strong_source });
                }
            }
        }
    }

    /// Records `JSON.parse(...) as AppConfig` / `yaml.parse(...) as AppConfig` assertions in production code.
    pub(super) fn config_load_assertion(&mut self, node: P<Node>) {
        if !self.is_production() {
            return;
        }
        let Some(expr) = node.expression().map(ast::skip_parentheses) else {
            return;
        };
        if expr.kind() != Kind::CallExpression {
            return;
        }
        let Some(callee) = expr.expression().map(ast::skip_parentheses) else {
            return;
        };
        let is_parse = is_json_or_config_parse(callee);
        if !is_parse {
            return;
        }
        let strong_source = is_strong_loader_callee(callee);
        if let Some(type_node) = node.type_node() {
            for target in self.type_node_targets(type_node) {
                self.facts.config_loads.push(ConfigLoad { target, at: self.loc(node), strong_source });
            }
        }
    }

    fn config_field(&mut self, member: P<Node>) -> Option<ConfigField> {
        let name = member.name().filter(|n| n.kind() != Kind::ComputedPropertyName)?;
        let key = self.decl_key(member)?;
        let nested = member.type_node().map(|t| self.type_node_targets(t)).unwrap_or_default();
        Some(ConfigField { key, at: self.loc(name), deprecated: ast::is_deprecated_declaration(member), nested })
    }

    fn type_node_targets(&mut self, type_node: P<Node>) -> Vec<SymbolKey> {
        let mut out = Vec::new();
        self.collect_type_node_targets(type_node, 0, &mut out);
        out.sort();
        out.dedup();
        out
    }

    fn collect_type_node_targets(&mut self, node: P<Node>, depth: u32, out: &mut Vec<SymbolKey>) {
        if depth > 4 {
            return;
        }
        let node = ast::skip_type_parentheses(node);
        match node.kind() {
            Kind::StringKeyword
            | Kind::NumberKeyword
            | Kind::BooleanKeyword
            | Kind::BigIntKeyword
            | Kind::SymbolKeyword
            | Kind::VoidKeyword
            | Kind::UndefinedKeyword
            | Kind::NullKeyword
            | Kind::NeverKeyword
            | Kind::AnyKeyword
            | Kind::UnknownKeyword
            | Kind::ObjectKeyword
            | Kind::IntrinsicKeyword
            | Kind::ThisType
            | Kind::LiteralType
            | Kind::TemplateLiteralType
            | Kind::FunctionType
            | Kind::ConstructorType => {}
            Kind::TypeLiteral if node.members().is_empty() => {}
            Kind::ArrayType => {
                self.collect_type_node_targets(node.as_array_type_node().element_type(), depth + 1, out);
            }
            Kind::UnionType => {
                for &member in node.as_union_type_node().types().nodes() {
                    self.collect_type_node_targets(member, depth + 1, out);
                }
            }
            Kind::IntersectionType => {
                for &member in node.as_intersection_type_node().types().nodes() {
                    self.collect_type_node_targets(member, depth + 1, out);
                }
            }
            Kind::TupleType => {
                for &element in node.as_tuple_type_node().elements().nodes() {
                    self.collect_type_node_targets(element, depth + 1, out);
                }
            }
            Kind::NamedTupleMember => {
                self.collect_type_node_targets(node.as_named_tuple_member().type_(), depth + 1, out);
            }
            Kind::OptionalType => {
                self.collect_type_node_targets(node.as_optional_type_node().type_(), depth + 1, out);
            }
            Kind::RestType => {
                self.collect_type_node_targets(node.as_rest_type_node().type_(), depth + 1, out);
            }
            Kind::TypeReference => {
                let tr = node.as_type_reference_node();
                if let Some(sym) = self.resolve(tr.type_name)
                    && let Some(&decl) = sym.declarations().first()
                    && let Some(key) = self.decl_key(decl)
                {
                    out.push(key);
                    if decl.kind() == Kind::TypeAliasDeclaration
                        && let Some(rhs) = decl.as_type_alias_declaration().type_.get()
                    {
                        self.collect_type_node_targets(rhs, depth + 1, out);
                    }
                }
                for &arg in node.type_arguments() {
                    self.collect_type_node_targets(arg, depth + 1, out);
                }
            }
            _ => {
                let t = self.checker.get_type_from_type_node_exported(node);
                self.collect_type_targets(t, depth, out);
            }
        }
    }

    fn collect_type_targets(&mut self, t: P<tsrs_checker::Type>, depth: u32, out: &mut Vec<SymbolKey>) {
        if depth > 4 {
            return;
        }
        if t.flags().intersects(TypeFlags::UnionOrIntersection) {
            for &part in t.types() {
                self.collect_type_targets(part, depth + 1, out);
            }
            return;
        }
        if let Some(alias) = t.alias().and_then(|alias| alias.symbol())
            && let Some(&decl) = alias.declarations().first()
            && let Some(key) = self.decl_key(decl)
        {
            out.push(key);
        }
        if let Some(sym) = t.symbol()
            && let Some(&decl) = sym.declarations().first()
            && let Some(key) = self.decl_key(decl)
        {
            out.push(key);
        }
        for &arg in self.reference_arguments(t) {
            self.collect_type_targets(arg, depth + 1, out);
        }
    }

    /// Unwraps chained calls on `z.object({ ... })` (`.strict()`, `.partial()`, `.default(...)`, `.refine(...)`, etc.)
    /// and returns the `{ ... }` object literal when the root call resolves to a `.d.ts` `z.object` declaration.
    fn zod_object_shape(&mut self, expr: P<Node>) -> Option<P<Node>> {
        let mut cur = ast::skip_parentheses(expr);
        for _ in 0..8 {
            if cur.kind() != Kind::CallExpression {
                return None;
            }
            let callee = cur.expression().map(ast::skip_parentheses)?;
            if callee.kind() != Kind::PropertyAccessExpression {
                return None;
            }
            let method = callee.name()?.text();
            if matches!(method, "passthrough" | "catchall") {
                return None;
            }
            if method == "object"
                && let [shape, ..] = cur.arguments()
                && ast::skip_parentheses(*shape).kind() == Kind::ObjectLiteralExpression
            {
                let is_zod = callee
                    .name()
                    .and_then(|name| self.resolve(name))
                    .is_some_and(|sym| declared_in_libs(sym) && is_zod_symbol(sym));
                if is_zod {
                    return Some(ast::skip_parentheses(*shape));
                }
            }
            cur = ast::skip_parentheses(callee.expression()?);
        }
        None
    }

    fn property_signature_fields(&mut self, members: &[P<Node>]) -> Vec<ConfigField> {
        members
            .iter()
            .filter(|member| member.kind() == Kind::PropertySignature)
            .filter_map(|&member| self.config_field(member))
            .collect()
    }

    fn push_config_type(&mut self, key: SymbolKey, fields: Vec<ConfigField>) {
        if !fields.is_empty() {
            let config_named = is_config_name(&key.name);
            self.facts.config_types.push(ConfigType { key, config_named, fields });
        }
    }

    fn resolve_chained_ident_decl(&mut self, expr: P<Node>) -> Option<P<Node>> {
        let mut cur = ast::skip_parentheses(expr);
        for _ in 0..6 {
            match cur.kind() {
                Kind::Identifier => {
                    return self.resolve(cur)?.declarations().first().copied();
                }
                Kind::CallExpression => {
                    let callee = cur.expression().map(ast::skip_parentheses)?;
                    if callee.kind() == Kind::PropertyAccessExpression {
                        cur = ast::skip_parentheses(callee.expression()?);
                        continue;
                    }
                    return None;
                }
                _ => return None,
            }
        }
        None
    }
}

fn is_generic_config_loader(callee: P<Node>) -> bool {
    if is_strong_loader_callee(callee) {
        return true;
    }
    let name = match callee.kind() {
        Kind::Identifier => Some(callee.text()),
        Kind::PropertyAccessExpression => callee.name().map(|n| n.text()),
        _ => None,
    };
    let Some(name) = name else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    matches!(lower.as_str(), "opts" | "options" | "config" | "env" | "flags" | "args" | "parse")
        || ["parse", "load", "read", "decode", "getconfig", "getoptions", "getsettings", "getenv"]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
}

fn is_config_name(name: &str) -> bool {
    CONFIG_SUFFIXES.iter().any(|suffix| name == *suffix || name.ends_with(suffix))
}

fn is_zod_symbol(symbol: P<tsrs_ast::Symbol>) -> bool {
    symbol.declarations().iter().any(|&decl| {
        let mut cur = decl.parent();
        while let Some(node) = cur {
            if node.kind() == Kind::ModuleDeclaration
                && node.name().is_some_and(|n| n.text().to_ascii_lowercase().contains("zod"))
            {
                return true;
            }
            cur = node.parent();
        }
        ast::get_source_file_of_node(decl).is_some_and(|file| file.file_name().to_ascii_lowercase().contains("zod"))
    })
}

fn is_env_or_config_input(arg: P<Node>) -> bool {
    let text = source_text(arg);
    text.contains("process.env")
        || text.contains("import.meta.env")
        || text.contains("Deno.env")
        || text.contains("Bun.env")
        || text.to_ascii_lowercase().contains("config")
}

fn is_strong_loader_callee(callee: P<Node>) -> bool {
    let text = source_text(callee);
    let lower = text.to_ascii_lowercase();
    STRONG_CONFIG_LOADERS.iter().any(|name| text.contains(name))
        || lower.contains("toml")
        || lower.contains("yaml")
        || lower.contains("loadconfig")
        || lower.contains("readconfig")
        || lower.contains("parseconfig")
}

fn is_json_or_config_parse(callee: P<Node>) -> bool {
    let text = source_text(callee);
    text == "JSON.parse" || is_strong_loader_callee(callee)
}
