use tsrs_ast::{self as ast, Kind, Node, Symbol, SymbolFlags};
use tsrs_checker::Type;
use tsrs_checker::types::{ContextFlags, ObjectFlags, TypeFlags};
use tsrs_core::P;

use super::{Extractor, in_declaration_file, resolve_alias, string_literal};
use crate::facts::{Import, ImportBinding, Location, NullCleanup, NullCleanupKind, Ref, RefKind, SymbolKey};

/// Methods of the lib collections that change the collection they are called on.
const MUTATORS: &[&str] = &[
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
    "set",
    "add",
    "delete",
    "clear",
];
pub(super) const COLLECTIONS: &[&str] = &["Array", "Map", "Set", "WeakMap", "WeakSet"];

const PRIMITIVE_HANDED_OUT: TypeFlags = TypeFlags::StringLike
    .union(TypeFlags::NumberLike)
    .union(TypeFlags::BooleanLike)
    .union(TypeFlags::BigIntLike)
    .union(TypeFlags::ESSymbolLike)
    .union(TypeFlags::Void)
    .union(TypeFlags::Undefined)
    .union(TypeFlags::Null)
    .union(TypeFlags::Never)
    .union(TypeFlags::AnyOrUnknown);

#[derive(Default)]
struct RefMeta {
    import: Import,
    from_class: Option<SymbolKey>,
    receiver: Option<SymbolKey>,
    fresh: bool,
    mapped_receiver: bool,
    write_statement: Option<Location>,
    direct_ident: bool,
    safe_keys: bool,
}

// korsai-ignore[impl-away-from-type]: this module adds the extractor's methods for one topic
impl Extractor<'_> {
    pub(super) fn reference(&mut self, identifier: P<Node>) {
        let Some(parent) = identifier.parent() else {
            return;
        };
        let shorthand = parent.kind() == Kind::ShorthandPropertyAssignment && parent.name() == Some(identifier);
        if (ast::is_declaration_name(identifier) && !shorthand) || parent.kind() == Kind::ExportAssignment {
            return;
        }
        let member = parent.kind() == Kind::PropertyAccessExpression && parent.name() == Some(identifier);
        let mut kinds = ref_kinds(identifier, if member { parent } else { identifier });
        let mut safe_keys = false;
        if kinds == [RefKind::Type] {
            let (refined, safe) = self.type_use(identifier);
            kinds = refined;
            safe_keys = safe;
        }
        let raw_symbol = if shorthand {
            self.checker.get_shorthand_assignment_value_symbol(Some(parent))
        } else {
            self.checker.get_symbol_at_location_exported(identifier)
        };
        let import = self.import_kind(parent, member, raw_symbol);
        if import == Import::Type && kinds.iter().any(|kind| kind.by_value()) {
            kinds = &[RefKind::Type];
        }
        let symbol = raw_symbol.map(|symbol| resolve_alias(self.checker, symbol));
        let member_read = member && kinds.iter().any(|kind| matches!(kind, RefKind::Read | RefKind::Call));
        if member_read && symbol.is_none_or(structural) {
            self.push_structural_read(identifier.text());
        }
        let Some(symbol) = symbol else {
            return;
        };
        let keys = self.keys(symbol);
        if keys.is_empty() {
            return;
        }
        if matches!(kinds, [RefKind::Type | RefKind::Keys | RefKind::Implements | RefKind::Extends]) {
            self.type_instantiation(identifier, symbol);
        }
        let meta = if member && kinds.contains(&RefKind::Write) {
            parent.expression().map(|object| self.member_write_meta(identifier, object)).unwrap_or_default()
        } else {
            let from_class = if member_read { self.class_around(identifier) } else { None };
            RefMeta { from_class, ..RefMeta::default() }
        };
        let reference = if member { parent } else { identifier };
        let write_statement =
            if kinds == [RefKind::Write] { self.pure_write_statement(reference, member) } else { None };
        let direct_ident = !member && !shorthand;
        self.push_refs(keys, kinds, identifier, RefMeta { import, write_statement, direct_ident, safe_keys, ..meta });
    }

    /// Whether the reference reaches its target through a static `import` in this file, and whether that import is
    /// type-only. Instance property/method accesses (`obj.prop`) return `Import::None` unless `obj` is a static
    /// namespace import (`import * as ns from "..."`).
    fn import_kind(&mut self, parent: P<Node>, member: bool, raw_symbol: Option<P<Symbol>>) -> Import {
        let binding = if member {
            let Some(object) = parent.expression().map(ast::skip_parentheses) else {
                return Import::None;
            };
            if object.kind() != Kind::Identifier {
                return Import::None;
            }
            let Some(namespace) = self.checker.get_symbol_at_location_exported(object) else {
                return Import::None;
            };
            namespace.declarations().first().copied().filter(|declaration| declaration.kind() == Kind::NamespaceImport)
        } else {
            raw_symbol.and_then(|symbol| symbol.declarations().first().copied()).filter(|declaration| {
                matches!(
                    declaration.kind(),
                    Kind::ImportSpecifier | Kind::NamespaceImport | Kind::ImportClause | Kind::ImportEqualsDeclaration
                )
            })
        };
        match binding {
            Some(declaration) if ast::is_type_only_import_declaration(declaration) => Import::Type,
            Some(_) => Import::Value,
            None => Import::None,
        }
    }

    fn member_write_meta(&mut self, site: P<Node>, object: P<Node>) -> RefMeta {
        RefMeta {
            import: Import::None,
            from_class: self.class_around(site),
            receiver: self.receiver(object),
            fresh: self.fresh(object),
            mapped_receiver: self.is_mapped_receiver(object),
            write_statement: None,
            direct_ident: false,
            safe_keys: false,
        }
    }

    fn push_refs(&mut self, keys: Vec<SymbolKey>, kinds: &[RefKind], node: P<Node>, meta: RefMeta) {
        if keys.is_empty() {
            return;
        }
        let at = self.loc(node);
        for to in keys {
            for &kind in kinds {
                self.facts.refs.push(Ref {
                    to: to.clone(),
                    kind,
                    import: meta.import,
                    at: at.clone(),
                    from_class: meta.from_class.clone(),
                    receiver: meta.receiver.clone(),
                    fresh: meta.fresh,
                    mapped_receiver: meta.mapped_receiver,
                    write_statement: meta.write_statement.clone(),
                    direct_ident: meta.direct_ident,
                    safe_keys: meta.safe_keys,
                });
            }
        }
    }

    /// `Box<string>`, `ns.Box<string>` in a type, or `Base<string>` / `ns.Base<string>` after `extends`, instantiates
    /// a project generic.
    fn type_instantiation(&mut self, identifier: P<Node>, symbol: P<Symbol>) {
        let mut named = identifier;
        while let Some(parent) = named.parent()
            && ((parent.kind() == Kind::QualifiedName && parent.as_qualified_name().right == named)
                || (parent.kind() == Kind::PropertyAccessExpression && parent.name() == Some(named)))
        {
            named = parent;
        }
        let Some(reference) = named.parent().filter(|parent| match parent.kind() {
            Kind::TypeReference => parent.as_type_reference_node().type_name == named,
            Kind::ExpressionWithTypeArguments => parent.expression() == Some(named),
            _ => false,
        }) else {
            return;
        };
        let Some(&declaration) = symbol
            .declarations()
            .first()
            .filter(|declaration| matches!(declaration.kind(), Kind::ClassDeclaration | Kind::InterfaceDeclaration))
        else {
            return;
        };
        let Some(generic) = self.generic_declaration(declaration) else {
            return;
        };
        if ast::is_node_descendant_of(reference, generic)
            || self.decl_key(declaration).is_none_or(|k| self.public.contains(&k))
        {
            return;
        }
        let instance = self.checker.get_type_from_type_node_exported(reference);
        let arguments = self.checker.get_type_arguments_exported(instance).to_vec();
        self.instantiation(reference, declaration, generic, arguments);
    }

    /// `x == null`, `x === undefined`, `typeof x === "undefined"`, `x ?? y`, `x?.y`, `x?.[y]` or `x?.()` on a
    /// parameter.
    pub(super) fn null_check(&mut self, node: P<Node>) {
        let Some(checked) =
            null_checked(node).map(ast::skip_parentheses).filter(|checked| checked.kind() == Kind::Identifier)
        else {
            return;
        };
        let Some(to) = self.param_key(checked) else {
            return;
        };
        self.push_refs(vec![to.clone()], &[RefKind::NullCheck], node, RefMeta::default());
        self.record_null_cleanup(node, to);
    }

    /// `if (x == null) ...` (without an `else`) on a parameter: dead once `x` is non-nullish.
    pub(super) fn null_guard(&mut self, node: P<Node>) {
        let data = node.as_if_statement();
        if data.else_statement.is_some() || !node.parent().is_some_and(is_statement_list) {
            return;
        }
        let Some(param) = self.null_guard_param(data.expression) else {
            return;
        };
        self.facts.null_cleanups.push(NullCleanup {
            param,
            kind: NullCleanupKind::DeleteNullGuard,
            at: self.loc(node),
        });
    }

    /// `x!` directly on a parameter identifier.
    pub(super) fn non_null_assertion(&mut self, node: P<Node>) {
        let operand = node.as_non_null_expression().expression();
        let inner = ast::skip_parentheses(operand);
        if inner.kind() != Kind::Identifier {
            return;
        }
        let Some(param) = self.param_key(inner) else {
            return;
        };
        let start = operand.end().expect_source("parsed nodes have source positions");
        let end = node.end().expect_source("parsed nodes have source positions").max(start);
        self.facts.null_cleanups.push(NullCleanup {
            param,
            kind: NullCleanupKind::DeleteSpan,
            at: self.span_loc(start, end),
        });
    }

    /// Named `import { ... }` bindings resolving to project declarations, for cleaning up imports of deleted types,
    /// plus detection of Node `worker_threads` worker entry files (`parentPort` / `workerData`).
    pub(super) fn import_declaration(&mut self, node: P<Node>) {
        let import_data = node.as_import_declaration();
        let is_worker_module = string_literal(import_data.module_specifier)
            .is_some_and(|spec| matches!(spec.as_str(), "worker_threads" | "node:worker_threads"));
        let Some(clause) = import_data.import_clause else {
            return;
        };
        let clause_data = clause.as_import_clause();
        let Some(named) = clause_data.named_bindings.filter(|bindings| bindings.kind() == Kind::NamedImports) else {
            return;
        };
        let elements = named.as_named_imports().elements().nodes();
        if is_worker_module
            && elements
                .iter()
                .any(|&spec| spec.name().is_some_and(|name| matches!(name.text(), "parentPort" | "workerData")))
        {
            self.facts.is_worker_thread = true;
        }
        let sole_in_statement = clause_data.name.is_none() && elements.len() == 1;
        let statement = self.loc(node);
        for &specifier in elements {
            if specifier.as_import_specifier().property_name().is_some() {
                self.has_aliased_import = true;
            }
            let Some(name) = specifier.name() else {
                continue;
            };
            let Some(symbol) = self.resolve(name) else {
                continue;
            };
            let Some(&declaration) = symbol.declarations().first() else {
                continue;
            };
            let Some(target) = self.decl_key(declaration) else {
                continue;
            };
            self.facts.import_bindings.push(ImportBinding {
                target,
                statement: statement.clone(),
                specifier: self.loc(specifier),
                sole_in_statement,
            });
        }
    }

    fn record_null_cleanup(&mut self, node: P<Node>, param: SymbolKey) {
        match node.kind() {
            Kind::PropertyAccessExpression => {
                if let Some(qdot) = node.question_dot_token() {
                    self.facts.null_cleanups.push(NullCleanup {
                        param,
                        kind: NullCleanupKind::OptionalDot,
                        at: self.loc(qdot),
                    });
                }
            }
            Kind::ElementAccessExpression | Kind::CallExpression => {
                if let Some(qdot) = node.question_dot_token() {
                    self.facts.null_cleanups.push(NullCleanup {
                        param,
                        kind: NullCleanupKind::DeleteSpan,
                        at: self.loc(qdot),
                    });
                }
            }
            Kind::BinaryExpression => {
                let data = node.as_binary_expression();
                if data.operator_token.kind() == Kind::QuestionQuestionToken {
                    let start = data.left.end().expect_source("parsed nodes have source positions");
                    let end = node.end().expect_source("parsed nodes have source positions").max(start);
                    self.facts.null_cleanups.push(NullCleanup {
                        param,
                        kind: NullCleanupKind::DeleteSpan,
                        at: self.span_loc(start, end),
                    });
                }
            }
            _ => {}
        }
    }

    fn param_key(&mut self, identifier: P<Node>) -> Option<SymbolKey> {
        let &declaration = self
            .checker
            .get_symbol_at_location_exported(identifier)
            .and_then(|symbol| symbol.declarations().first())?;
        (declaration.kind() == Kind::Parameter).then(|| self.decl_key(declaration))?
    }

    /// If `expr` is strictly a nullish test of one parameter (`x == null`, `x === undefined`, `typeof x === "undefined"`,
    /// or `||` of such tests on the same parameter), returns that parameter's key.
    fn null_guard_param(&mut self, expr: P<Node>) -> Option<SymbolKey> {
        let expr = ast::skip_parentheses(expr);
        if expr.kind() != Kind::BinaryExpression {
            return None;
        }
        let data = expr.as_binary_expression();
        let (left, right) = (data.left, data.right.get());
        match data.operator_token.kind() {
            Kind::BarBarToken => {
                let a = self.null_guard_param(left)?;
                let b = self.null_guard_param(right)?;
                (a == b).then_some(a)
            }
            Kind::EqualsEqualsToken | Kind::EqualsEqualsEqualsToken => {
                let target = ast::skip_parentheses(nullish_compared(left, right)?);
                (target.kind() == Kind::Identifier).then(|| self.param_key(target))?
            }
            _ => None,
        }
    }

    /// If `reference` is the target of a standalone pure write statement (`this.count++`, `this.x = 0`, etc.) in a
    /// statement list, returns the span of that `ExpressionStatement`.
    fn pure_write_statement(&mut self, reference: P<Node>, member: bool) -> Option<Location> {
        if member
            && let Some(receiver) = reference.expression()
            && !self.is_pure_expr(receiver)
        {
            return None;
        }
        let mut target = reference;
        while let Some(parent) = target.parent()
            && parent.kind() == Kind::ParenthesizedExpression
        {
            target = parent;
        }
        let write_expr = target.parent()?;
        match write_expr.kind() {
            Kind::BinaryExpression => {
                let data = write_expr.as_binary_expression();
                if data.left != target || !ast::is_assignment_operator(data.operator_token.kind()) {
                    return None;
                }
                if !self.is_pure_expr(data.right.get()) {
                    return None;
                }
            }
            Kind::PrefixUnaryExpression => {
                let data = write_expr.as_prefix_unary_expression();
                if !matches!(data.operator, Kind::PlusPlusToken | Kind::MinusMinusToken) {
                    return None;
                }
            }
            Kind::PostfixUnaryExpression => {
                let data = write_expr.as_postfix_unary_expression();
                if !matches!(data.operator, Kind::PlusPlusToken | Kind::MinusMinusToken) {
                    return None;
                }
            }
            _ => return None,
        }
        let stmt = write_expr.parent().filter(|parent| parent.kind() == Kind::ExpressionStatement)?;
        stmt.parent().is_some_and(is_statement_list).then(|| self.loc(stmt))
    }

    /// Whether evaluating `node` has no observable side effects (literals, names, simple non-getter property reads,
    /// pure containers and operators — never arbitrary calls).
    pub(super) fn is_pure_expr(&mut self, node: P<Node>) -> bool {
        self.pure_expr(node, 0)
    }

    fn pure_expr(&mut self, node: P<Node>, depth: u32) -> bool {
        const MAX_DEPTH: u32 = 16;
        if depth > MAX_DEPTH {
            return false;
        }
        let node = ast::skip_parentheses(node);
        match node.kind() {
            Kind::StringLiteral
            | Kind::NoSubstitutionTemplateLiteral
            | Kind::NumericLiteral
            | Kind::BigIntLiteral
            | Kind::TrueKeyword
            | Kind::FalseKeyword
            | Kind::NullKeyword
            | Kind::RegularExpressionLiteral
            | Kind::ThisKeyword
            | Kind::Identifier => true,
            Kind::PropertyAccessExpression => {
                let Some(object) = node.expression() else {
                    return false;
                };
                if !self.pure_expr(object, depth + 1) {
                    return false;
                }
                let is_getter = node
                    .name()
                    .and_then(|name| self.checker.get_symbol_at_location_exported(name))
                    .is_some_and(|symbol| symbol.flags().contains(SymbolFlags::GetAccessor));
                !is_getter
            }
            Kind::PrefixUnaryExpression => {
                let data = node.as_prefix_unary_expression();
                matches!(data.operator, Kind::PlusToken | Kind::MinusToken | Kind::TildeToken | Kind::ExclamationToken)
                    && self.pure_expr(data.operand, depth + 1)
            }
            Kind::TypeOfExpression | Kind::VoidExpression | Kind::AsExpression | Kind::SatisfiesExpression => {
                node.expression().is_some_and(|expr| self.pure_expr(expr, depth + 1))
            }
            Kind::NonNullExpression => self.pure_expr(node.as_non_null_expression().expression(), depth + 1),
            Kind::BinaryExpression => {
                let data = node.as_binary_expression();
                !ast::is_assignment_operator(data.operator_token.kind())
                    && data.operator_token.kind() != Kind::CommaToken
                    && self.pure_expr(data.left, depth + 1)
                    && self.pure_expr(data.right.get(), depth + 1)
            }
            Kind::ConditionalExpression => {
                let data = node.as_conditional_expression();
                self.pure_expr(data.condition, depth + 1)
                    && self.pure_expr(data.when_true, depth + 1)
                    && self.pure_expr(data.when_false, depth + 1)
            }
            Kind::ArrayLiteralExpression => node
                .as_array_literal_expression()
                .elements
                .nodes()
                .iter()
                .all(|&el| el.kind() != Kind::SpreadElement && self.pure_expr(el, depth + 1)),
            Kind::ObjectLiteralExpression => {
                node.as_object_literal_expression().properties.nodes().iter().all(|&prop| match prop.kind() {
                    Kind::PropertyAssignment => prop.initializer().is_some_and(|v| self.pure_expr(v, depth + 1)),
                    Kind::ShorthandPropertyAssignment => true,
                    _ => false,
                })
            }
            Kind::TemplateExpression => node
                .as_template_expression()
                .template_spans()
                .nodes()
                .iter()
                .all(|&span| span.expression().is_some_and(|expr| self.pure_expr(expr, depth + 1))),
            Kind::NewExpression => {
                node.arguments().is_empty()
                    && node.expression().map(ast::skip_parentheses).is_some_and(|callee| {
                        callee.kind() == Kind::Identifier
                            && matches!(callee.text(), "Map" | "Set" | "WeakMap" | "WeakSet")
                    })
            }
            _ => false,
        }
    }

    /// The keys of a symbol's declarations. A property of a union type stands for the property of every member,
    /// so it has a key for each declaration.
    fn keys(&mut self, symbol: P<Symbol>) -> Vec<SymbolKey> {
        let mut keys: Vec<_> =
            symbol.declarations().iter().filter_map(|&declaration| self.decl_key(declaration)).collect();
        keys.sort();
        keys.dedup();
        keys
    }

    fn class_around(&mut self, node: P<Node>) -> Option<SymbolKey> {
        ast::get_containing_class(node).and_then(|class| self.decl_key(class))
    }

    /// The declared symbol of a property access receiver (`obj` in `obj.prop` or `ns.obj` in `ns.obj.prop`).
    fn receiver(&mut self, object: P<Node>) -> Option<SymbolKey> {
        let object = ast::skip_parentheses(object);
        let target = match object.kind() {
            Kind::Identifier => object,
            Kind::PropertyAccessExpression => object.name()?,
            _ => return None,
        };
        let &declaration = self.resolve(target)?.declarations().first()?;
        self.decl_key(declaration)
    }

    /// Whether `object`'s non-nullable type is a mapped type (or a union of mapped types). Properties of mapped
    /// types inherit declarations from their source object or class without referring to an instance of it.
    fn is_mapped_receiver(&mut self, object: P<Node>) -> bool {
        let is_mapped = |t: P<Type>| {
            t.flags().intersects(TypeFlags::Object)
                && t.object_flags().intersects(ObjectFlags::Mapped | ObjectFlags::ReverseMapped)
        };
        let t = self.checker.get_type_at_location(object);
        let t = self.checker.get_non_nullable_type(t);
        if is_mapped(t) {
            return true;
        }
        if t.flags().intersects(TypeFlags::Union) {
            let constituents = t.types();
            return !constituents.is_empty() && constituents.iter().all(|&member| is_mapped(member));
        }
        false
    }

    /// Whether `object` is a variable that the code around it has just set to a new object.
    fn fresh(&mut self, object: P<Node>) -> bool {
        let object = ast::skip_parentheses(object);
        if object.kind() != Kind::Identifier {
            return false;
        }
        let Some(&declaration) =
            self.checker.get_symbol_at_location_exported(object).and_then(|symbol| symbol.declarations().first())
        else {
            return false;
        };
        declaration.kind() == Kind::VariableDeclaration
            && declaration
                .initializer()
                .map(ast::skip_parentheses)
                .is_some_and(|value| matches!(value.kind(), Kind::NewExpression | Kind::ObjectLiteralExpression))
            && ast::get_containing_function(declaration) == ast::get_containing_function(object)
    }

    /// Refines a use in a type position: whether it reads the type's member names or makes an object of the type.
    /// The second tuple element is `true` when `RefKind::Keys` comes from a safe wrapper (`Partial`, `Readonly`,
    /// `Required`) that keeps individual field reads distinct.
    fn type_use(&mut self, identifier: P<Node>) -> (&'static [RefKind], bool) {
        let mut named = identifier;
        while let Some(parent) = named.parent()
            && parent.kind() == Kind::QualifiedName
        {
            named = parent;
        }
        let Some(reference) = named.parent().filter(|parent| parent.kind() == Kind::TypeReference) else {
            return (&[RefKind::Type], false);
        };
        let mut outer = reference;
        while let Some(parent) = outer.parent()
            && parent.kind() == Kind::ParenthesizedType
        {
            outer = parent;
        }
        let Some(context) = outer.parent() else {
            return (&[RefKind::Type], false);
        };
        let (keys, safe_keys) = match context.kind() {
            Kind::TypeOperator => (context.as_type_operator_node().operator == Kind::KeyOfKeyword, false),
            Kind::IndexedAccessType => (context.as_indexed_access_type_node().object_type == outer, false),
            Kind::TypeReference => {
                let alias = context.as_type_reference_node().type_name;
                let sym = self.checker.get_symbol_at_location_exported(alias);
                let is_alias = sym.is_some_and(|symbol| symbol.flags().contains(SymbolFlags::TypeAlias));
                let safe = is_alias
                    && sym.is_some_and(|symbol| {
                        matches!(symbol.name(), "Partial" | "Readonly" | "Required") && super::declared_in_libs(symbol)
                    });
                (is_alias, safe)
            }
            _ => (false, false),
        };
        if keys {
            return (&[RefKind::Keys], safe_keys);
        }
        let made = match context.kind() {
            Kind::AsExpression | Kind::TypeAssertionExpression => context
                .expression()
                .is_some_and(|value| ast::skip_parentheses(value).kind() != Kind::ObjectLiteralExpression),
            Kind::CallExpression | Kind::NewExpression => context.type_arguments().contains(&outer),
            _ => false,
        };
        (if made { &[RefKind::Implements] } else { &[RefKind::Type] }, false)
    }

    /// An object literal that its context types with a project interface or class implements that type.
    pub(super) fn contextually_typed(&mut self, literal: P<Node>) {
        let Some(contextual) = self.checker.get_contextual_type_exported(literal, ContextFlags::None) else {
            return;
        };
        let contextual = self.checker.get_non_nullable_type(contextual);
        let Some(symbol) =
            contextual.symbol().filter(|symbol| symbol.flags().intersects(SymbolFlags::Interface | SymbolFlags::Class))
        else {
            return;
        };
        let keys = self.keys(symbol);
        self.push_refs(keys, &[RefKind::Implements], literal, RefMeta::default());
    }

    /// A call of a collection method that changes the collection: `a.items.push(x)` changes `items`,
    /// `a.list().push(x)` changes what `list` returns, and `cache.set(k, v)` changes `cache`.
    pub(super) fn mutation(&mut self, callee: P<Node>) {
        if callee.kind() != Kind::PropertyAccessExpression {
            return;
        }
        let Some(method) = callee.name().filter(|name| MUTATORS.contains(&name.text())) else {
            return;
        };
        let collection_method = self.checker.get_symbol_at_location_exported(method).is_some_and(|symbol| {
            symbol.declarations().iter().any(|&declaration| {
                declaration.parent().is_some_and(|owner| {
                    owner.kind() == Kind::InterfaceDeclaration
                        && owner.name().is_some_and(|name| COLLECTIONS.contains(&name.text()))
                        && in_declaration_file(owner)
                })
            })
        });
        if !collection_method {
            return;
        }
        let Some(receiver) = callee.expression().map(ast::skip_parentheses) else {
            return;
        };
        let access = match receiver.kind() {
            Kind::PropertyAccessExpression => receiver,
            Kind::CallExpression => match receiver.expression().map(ast::skip_parentheses) {
                Some(method) if method.kind() == Kind::PropertyAccessExpression => method,
                _ => return,
            },
            Kind::Identifier => {
                if let Some(symbol) = self.resolve(receiver) {
                    let keys = self.keys(symbol);
                    self.push_refs(keys, &[RefKind::Mutate], receiver, RefMeta::default());
                }
                return;
            }
            _ => return,
        };
        let (Some(holder), Some(object)) = (access.name(), access.expression()) else {
            return;
        };
        let Some(symbol) = self.resolve(holder) else {
            return;
        };
        let keys = self.keys(symbol);
        if keys.is_empty() {
            return;
        }
        let meta = self.member_write_meta(access, object);
        self.push_refs(keys, &[RefKind::Mutate], holder, meta);
    }

    pub(super) fn destructured(&mut self, element: P<Node>) {
        let Some(pattern) = element.parent().filter(|pattern| pattern.kind() == Kind::ObjectBindingPattern) else {
            return;
        };
        let data = element.as_binding_element();
        if let Some(name) = data.property_name().or(data.name())
            && matches!(name.kind(), Kind::Identifier | Kind::StringLiteral)
        {
            let text = name.text();
            self.push_structural_read(text);
            let container = self.checker.get_type_at_location(pattern);
            let container = self.checker.get_non_nullable_type(container);
            if let Some(prop) = self.checker.get_property_of_type_exported(container, text) {
                let keys = self.keys(prop);
                self.push_refs(keys, &[RefKind::Read], name, RefMeta::default());
            }
        }
    }

    pub(super) fn element_access(&mut self, access: P<Node>) {
        let data = access.as_element_access_expression();
        if let Some(name) = string_literal(data.argument_expression) {
            self.push_structural_read(&name);
            let container = self.checker.get_type_at_location(data.expression);
            let container = self.checker.get_non_nullable_type(container);
            if let Some(prop) = self.checker.get_property_of_type_exported(container, &name) {
                let keys = self.keys(prop);
                self.push_refs(keys, &[RefKind::Read], data.argument_expression, RefMeta::default());
            }
        } else {
            self.whole_read(data.expression);
        }
    }

    /// Hands every argument of a call to code outside the project, which may read all of it.
    pub(super) fn pass_out(&mut self, call: P<Node>) {
        for &arg in call.arguments() {
            self.passed_out(arg);
        }
    }

    /// Hands a value to code outside the project by assigning it to a property of an object the project does
    /// not declare: `ctx.body = { data: present(user) }`.
    pub(super) fn assigned_out(&mut self, assignment: P<Node>) {
        let data = assignment.as_binary_expression();
        let target = ast::skip_parentheses(data.left);
        if data.operator_token.kind() != Kind::EqualsToken
            || !matches!(target.kind(), Kind::PropertyAccessExpression | Kind::ElementAccessExpression)
        {
            return;
        }
        let Some(object) = target.expression() else {
            return;
        };
        let owner = self.checker.get_type_at_location(object);
        let declared_here = owner
            .symbol()
            .and_then(|symbol| symbol.declarations().first().copied())
            .is_some_and(|declaration| self.decl_key(declaration).is_some());
        if !declared_here {
            self.passed_out(data.right.get());
        }
    }

    fn passed_out(&mut self, value: P<Node>) {
        let value = ast::skip_parentheses(value);
        match value.kind() {
            Kind::ObjectLiteralExpression => {
                for &property in value.as_object_literal_expression().properties.nodes() {
                    match property.kind() {
                        Kind::PropertyAssignment => {
                            if let Some(initializer) = property.initializer() {
                                self.passed_out(initializer);
                            }
                        }
                        Kind::ShorthandPropertyAssignment => {
                            if let Some(name) = property.name() {
                                self.passed_out(name);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Kind::ArrayLiteralExpression => {
                for &element in value.as_array_literal_expression().elements.nodes() {
                    self.passed_out(element);
                }
            }
            Kind::SpreadElement => {
                if let Some(expression) = value.expression() {
                    self.passed_out(expression);
                }
            }
            Kind::Identifier
            | Kind::ThisKeyword
            | Kind::PropertyAccessExpression
            | Kind::ElementAccessExpression
            | Kind::NewExpression
            | Kind::CallExpression => {
                let handed = self.checker.get_type_at_location(value);
                self.handed_out(handed, 0);
            }
            _ => {}
        }
    }

    /// Code outside the project may read all of a value of type `t`, and of the values it holds: the members of a
    /// union and the elements of an array, a tuple, a collection or a promise.
    fn handed_out(&mut self, t: P<Type>, depth: u32) {
        const DEEPEST: u32 = 4;
        if depth > DEEPEST {
            return;
        }
        let flags = t.flags();
        if flags.intersects(PRIMITIVE_HANDED_OUT)
            && !flags.intersects(TypeFlags::UnionOrIntersection | TypeFlags::Object)
        {
            return;
        }
        if depth == 0 && !self.cache.mark_handed_out(t) {
            return;
        }
        let parts = if flags.intersects(TypeFlags::UnionOrIntersection) {
            t.types()
        } else {
            self.whole_read_type(t);
            self.reference_arguments(t)
        };
        for &part in parts {
            self.handed_out(part, depth + 1);
        }
    }

    pub(super) fn whole_read(&mut self, expression: P<Node>) {
        let t = self.checker.get_type_at_location(expression);
        let t = self.checker.get_non_nullable_type(t);
        self.whole_read_type(t);
    }

    fn whole_read_type(&mut self, t: P<Type>) {
        if let Some(alias) = t.alias().and_then(|alias| alias.symbol())
            && let Some(&declaration) = alias.declarations().first()
            && let Some(key) = self.decl_key(declaration)
        {
            self.push_whole_read(key);
        }
        if let Some(symbol) =
            t.symbol().filter(|symbol| symbol.flags().intersects(SymbolFlags::Class | SymbolFlags::Interface))
        {
            if let Some(&declaration) = symbol.declarations().first()
                && let Some(key) = self.decl_key(declaration)
            {
                self.push_whole_read(key);
            }
            return;
        }
        // For inferred Zod schema output types (`z.infer<typeof ConfigSchema>`), properties carry the
        // `PropertyAssignment` declarations inside the schema's object literal; mark the enclosing schema variable
        // as read whole when the parsed config object escapes to external code or is spread.
        if t.flags().contains(TypeFlags::Object) {
            for prop in self.checker.get_properties_of_type_exported(t) {
                if let Some(&decl) = prop.declarations().first()
                    && decl.kind() == Kind::PropertyAssignment
                    && let Some(var_decl) = enclosing_top_level_var(decl)
                    && let Some(key) = self.decl_key(var_decl)
                {
                    self.push_whole_read(key);
                    break;
                }
            }
        }
    }

    pub(super) fn name_compare(&mut self, node: P<Node>) {
        self.facts.name_compares.extend(compared_name(node));
    }
}

/// A project interface or type literal may describe a class's instances, so a member read through one, or through
/// no declaration at all, may read a class member without naming it. A lib declaration describes lib objects.
fn structural(symbol: P<Symbol>) -> bool {
    symbol.declarations().is_empty()
        || symbol.declarations().iter().any(|&declaration| {
            matches!(declaration.kind(), Kind::PropertySignature | Kind::MethodSignature)
                && !in_declaration_file(declaration)
        })
}

/// The operand that `node` checks for `null` or `undefined`.
fn null_checked(node: P<Node>) -> Option<P<Node>> {
    if node.kind() != Kind::BinaryExpression {
        return node.question_dot_token().and(node.expression());
    }
    let data = node.as_binary_expression();
    let (left, right) = (data.left, data.right.get());
    match data.operator_token.kind() {
        Kind::QuestionQuestionToken => Some(left),
        operator if is_equality(operator) => nullish_compared(left, right),
        _ => None,
    }
}

fn nullish_compared(left: P<Node>, right: P<Node>) -> Option<P<Node>> {
    if is_nullish(right) {
        Some(left)
    } else if is_nullish(left) {
        Some(right)
    } else {
        typeof_undefined(left, right).or_else(|| typeof_undefined(right, left))
    }
}

/// `x` in `typeof x === "undefined"`.
fn typeof_undefined(typeof_side: P<Node>, other: P<Node>) -> Option<P<Node>> {
    let typeof_side = ast::skip_parentheses(typeof_side);
    if typeof_side.kind() != Kind::TypeOfExpression || string_literal(other).as_deref() != Some("undefined") {
        return None;
    }
    typeof_side.expression()
}

/// The string literal that `node` compares some value's `name` with: `error.name === "NotFound"`, or a `case` of
/// a `switch (error.name)`.
fn compared_name(node: P<Node>) -> Option<String> {
    let reads_name = |node: P<Node>| {
        let node = ast::skip_parentheses(node);
        node.kind() == Kind::PropertyAccessExpression && node.name().is_some_and(|name| name.text() == "name")
    };
    if node.kind() == Kind::CaseClause {
        let switch = node.parent()?.parent()?;
        if !switch.expression().is_some_and(reads_name) {
            return None;
        }
        return node.expression().and_then(string_literal);
    }
    let data = node.as_binary_expression();
    if !is_equality(data.operator_token.kind()) {
        return None;
    }
    let (left, right) = (data.left, data.right.get());
    if reads_name(left) {
        string_literal(right)
    } else if reads_name(right) {
        string_literal(left)
    } else {
        None
    }
}

fn enclosing_top_level_var(mut node: P<Node>) -> Option<P<Node>> {
    while let Some(parent) = node.parent() {
        if parent.kind() == Kind::VariableDeclaration {
            return super::is_top_level_var(parent).then_some(parent);
        }
        node = parent;
    }
    None
}

fn is_statement_list(node: P<Node>) -> bool {
    matches!(node.kind(), Kind::Block | Kind::SourceFile | Kind::CaseClause | Kind::DefaultClause | Kind::ModuleBlock)
}

fn is_equality(operator: Kind) -> bool {
    matches!(
        operator,
        Kind::EqualsEqualsToken
            | Kind::EqualsEqualsEqualsToken
            | Kind::ExclamationEqualsToken
            | Kind::ExclamationEqualsEqualsToken
    )
}

fn is_nullish(node: P<Node>) -> bool {
    let node = ast::skip_parentheses(node);
    match node.kind() {
        Kind::NullKeyword | Kind::VoidExpression => true,
        Kind::Identifier => node.text() == "undefined",
        _ => false,
    }
}

/// How `identifier` uses what it names. `reference` is the expression that names it: the identifier itself, or
/// the property access it ends.
fn ref_kinds(identifier: P<Node>, reference: P<Node>) -> &'static [RefKind] {
    let parent = reference.parent();
    // `extends` names an expression, `implements` a type.
    if let Some(clause) = parent
        .filter(|parent| matches!(parent.kind(), Kind::ExpressionWithTypeArguments | Kind::TypeReference))
        .and_then(|parent| parent.parent())
        .filter(|clause| clause.kind() == Kind::HeritageClause)
        && clause.parent().is_some_and(|class| matches!(class.kind(), Kind::ClassDeclaration | Kind::ClassExpression))
    {
        return if clause.as_heritage_clause().token == Kind::ExtendsKeyword {
            &[RefKind::Extends]
        } else {
            &[RefKind::Implements]
        };
    }
    if ast::is_part_of_type_node(identifier) || ast::is_part_of_type_query(identifier) {
        return &[RefKind::Type];
    }
    let Some(parent) = parent else {
        return &[RefKind::Read];
    };
    match parent.kind() {
        Kind::BinaryExpression
            if parent.as_binary_expression().operator_token.kind() == Kind::InstanceOfKeyword
                && parent.as_binary_expression().right.get() == reference =>
        {
            return &[RefKind::InstanceOf];
        }
        Kind::CallExpression | Kind::NewExpression if parent.expression() == Some(reference) => {
            return &[RefKind::Call];
        }
        Kind::TaggedTemplateExpression if parent.as_tagged_template_expression().tag == reference => {
            return &[RefKind::Call];
        }
        _ => {}
    }
    if ast::is_write_only_access(identifier) {
        &[RefKind::Write]
    } else if ast::is_write_access(identifier) {
        if result_unused(reference) { &[RefKind::Write] } else { &[RefKind::Read, RefKind::Write] }
    } else {
        &[RefKind::Read]
    }
}

/// Whether the update or compound assignment that `reference` is the target of stands where its value is unused.
fn result_unused(reference: P<Node>) -> bool {
    let mut target = reference;
    while let Some(parent) = target.parent()
        && parent.kind() == Kind::ParenthesizedExpression
    {
        target = parent;
    }
    let Some(update) = target.parent() else {
        return false;
    };
    let Some(context) = update.parent() else {
        return false;
    };
    match context.kind() {
        Kind::ExpressionStatement | Kind::VoidExpression => true,
        Kind::ForStatement => context.as_for_statement().incrementor == Some(update),
        Kind::BinaryExpression => {
            let data = context.as_binary_expression();
            data.operator_token.kind() == Kind::CommaToken && data.left == update
        }
        _ => false,
    }
}
