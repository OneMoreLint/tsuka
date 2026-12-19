use std::collections::BTreeMap;

use tsrs_ast::{self as ast, Kind, ModifierFlags, Node, Symbol, SymbolFlags};
use tsrs_checker::Type;
use tsrs_checker::types::{ContextFlags, ObjectFlags, TypeFlags};
use tsrs_core::P;

use super::{
    ClassField, Extractor, KEYED_COLLECTIONS, declared_in_libs, in_declaration_file, is_statement_list,
    is_top_level_var, member_or_ident, resolve_alias, string_literal,
};
use crate::facts::{Import, Location, Ref, RefKind, SymbolKey, WriteMeta};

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

#[derive(Clone, Default)]
struct RefMeta {
    import: Import,
    from_class: Option<SymbolKey>,
    write: Option<WriteMeta>,
    direct_ident: bool,
}

enum SymbolKeys {
    Empty,
    One(SymbolKey),
    Many(Vec<SymbolKey>),
}

impl SymbolKeys {
    fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }
}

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
        let reference = if member { parent } else { identifier };
        let mut kinds = ref_kinds(identifier, reference);
        if kinds == [RefKind::Type] {
            kinds = self.type_use(identifier);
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
        if member_read
            && symbol.is_none_or(structural)
            && let Some(object) = parent.expression()
        {
            self.structural_read(object, identifier.text(), symbol.is_some());
        }
        let Some(symbol) = symbol else {
            return;
        };
        let keys = self.keys(symbol);
        if keys.is_empty() {
            return;
        }
        if matches!(kinds, [RefKind::Type | RefKind::Keys { .. } | RefKind::Implements | RefKind::Extends]) {
            self.type_instantiation(identifier, symbol);
        }
        let mut meta = if member && kinds.contains(&RefKind::Write) {
            parent.expression().map_or_default(|object| self.member_write_meta(identifier, object))
        } else {
            let from_class = if member_read { self.class_around(identifier) } else { None };
            RefMeta { from_class, ..RefMeta::default() }
        };
        if kinds == [RefKind::Write]
            && let Some(statement) = self.pure_write_statement(reference, member)
        {
            meta.write.get_or_insert_with(WriteMeta::default).statement = Some(statement);
        }
        meta.import = import;
        meta.direct_ident = !member && !shorthand;
        self.push_refs(keys, kinds, identifier, meta);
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
        let receiver = self.receiver(object);
        let fresh = self.fresh(object);
        let mapped_receiver = self.is_mapped_receiver(object);
        let write = (receiver.is_some() || fresh || mapped_receiver).then_some(WriteMeta {
            receiver,
            fresh,
            mapped_receiver,
            statement: None,
        });
        RefMeta { import: Import::None, from_class: self.class_around(site), write, direct_ident: false }
    }

    /// `require("./x")` with an untyped result, as in a TypeScript file without `import x = require("./x")`, or
    /// `jest.requireActual("./x")`. Every export of the project module escapes into a value that the checker cannot
    /// follow, so its calls cannot be counted.
    pub(super) fn untyped_require(&mut self, call: P<Node>) {
        let loader = member_or_ident(call.as_call_expression().expression).map(|name| name.text());
        if !matches!(loader, Some("require" | "requireActual" | "requireMock")) {
            return;
        }
        let Some(specifier) = call.arguments().first().and_then(|&argument| string_literal(argument)) else {
            return;
        };
        if !self.checker.get_type_at_location(call).flags().intersects(TypeFlags::AnyOrUnknown) {
            return;
        }
        let Some(module) = (self.own_module)(specifier, self.file.file_name()).and_then(|file| file.symbol()) else {
            return;
        };
        let at = self.loc(call);
        for export in self.checker.get_exports_of_module_exported(module) {
            let target = resolve_alias(self.checker, export);
            if let Some(key) = self.symbol_decl_key(target) {
                self.push_single_ref(key, RefKind::Escape, at.clone(), RefMeta::default());
            }
        }
    }

    pub(super) fn push_null_check_ref(&mut self, to: SymbolKey, at: Location) {
        self.push_single_ref(to, RefKind::NullCheck, at, RefMeta::default());
    }

    fn push_single_ref(&mut self, to: SymbolKey, kind: RefKind, at: Location, meta: RefMeta) {
        let write = matches!(kind, RefKind::Write | RefKind::Mutate).then(|| meta.write.map(Box::new)).flatten();
        self.facts.refs.push(Ref {
            to,
            kind,
            import: meta.import,
            at,
            from_class: meta.from_class,
            write,
            direct_ident: meta.direct_ident,
        });
    }

    fn push_refs(&mut self, keys: SymbolKeys, kinds: &[RefKind], node: P<Node>, meta: RefMeta) {
        let Some((&last_kind, rest_kinds)) = kinds.split_last() else {
            return;
        };
        match keys {
            SymbolKeys::Empty => {}
            SymbolKeys::One(to) => {
                let at = self.loc(node);
                for &kind in rest_kinds {
                    self.push_single_ref(to.clone(), kind, at.clone(), meta.clone());
                }
                self.push_single_ref(to, last_kind, at, meta);
            }
            SymbolKeys::Many(keys) => {
                let at = self.loc(node);
                for to in keys {
                    for &kind in rest_kinds {
                        self.push_single_ref(to.clone(), kind, at.clone(), meta.clone());
                    }
                    self.push_single_ref(to, last_kind, at.clone(), meta.clone());
                }
            }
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
        let target = skip_parenthesized_ancestors(reference);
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
                        callee.kind() == Kind::Identifier && KEYED_COLLECTIONS.contains(&callee.text())
                    })
            }
            _ => false,
        }
    }

    /// The keys of a symbol's declarations. A property of a union type stands for the property of every member,
    /// so it has a key for each declaration.
    fn keys(&mut self, symbol: P<Symbol>) -> SymbolKeys {
        match symbol.declarations() {
            [] => SymbolKeys::Empty,
            [only] => match self.decl_key(*only) {
                Some(key) => SymbolKeys::One(key),
                None => SymbolKeys::Empty,
            },
            declarations => {
                let mut keys: Vec<_> =
                    declarations.iter().filter_map(|&declaration| self.decl_key(declaration)).collect();
                keys.sort();
                keys.dedup();
                if keys.len() <= 1 {
                    keys.pop().map_or(SymbolKeys::Empty, SymbolKeys::One)
                } else {
                    SymbolKeys::Many(keys)
                }
            }
        }
    }

    fn class_around(&mut self, node: P<Node>) -> Option<SymbolKey> {
        ast::get_containing_class(node).and_then(|class| self.decl_key(class))
    }

    /// The declared symbol of a property access receiver (`obj` in `obj.prop` or `ns.obj` in `ns.obj.prop`).
    fn receiver(&mut self, object: P<Node>) -> Option<SymbolKey> {
        let target = member_or_ident(object)?;
        let declaration = self.resolve_decl(target)?;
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
    fn type_use(&mut self, identifier: P<Node>) -> &'static [RefKind] {
        let mut named = identifier;
        while let Some(parent) = named.parent()
            && parent.kind() == Kind::QualifiedName
        {
            named = parent;
        }
        let Some(reference) = named.parent().filter(|parent| parent.kind() == Kind::TypeReference) else {
            return &[RefKind::Type];
        };
        let mut outer = reference;
        while let Some(parent) = outer.parent()
            && parent.kind() == Kind::ParenthesizedType
        {
            outer = parent;
        }
        let Some(context) = outer.parent() else {
            return &[RefKind::Type];
        };
        match context.kind() {
            Kind::TypeOperator if context.as_type_operator_node().operator == Kind::KeyOfKeyword => {
                &[RefKind::Keys { safe: false }]
            }
            Kind::IndexedAccessType if context.as_indexed_access_type_node().object_type == outer => {
                &[RefKind::Keys { safe: false }]
            }
            Kind::TypeReference => {
                let alias = context.as_type_reference_node().type_name;
                let sym = self.checker.get_symbol_at_location_exported(alias);
                if let Some(symbol) = sym
                    && symbol.flags().contains(SymbolFlags::TypeAlias)
                {
                    let safe = matches!(symbol.name(), "Partial" | "Readonly" | "Required") && declared_in_libs(symbol);
                    if safe { &[RefKind::Keys { safe: true }] } else { &[RefKind::Keys { safe: false }] }
                } else {
                    &[RefKind::Type]
                }
            }
            Kind::AsExpression | Kind::TypeAssertionExpression
                if context
                    .expression()
                    .is_some_and(|value| ast::skip_parentheses(value).kind() != Kind::ObjectLiteralExpression) =>
            {
                &[RefKind::Implements]
            }
            Kind::CallExpression | Kind::NewExpression if context.type_arguments().contains(&outer) => {
                &[RefKind::Implements]
            }
            _ => &[RefKind::Type],
        }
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

    fn read_named_property(&mut self, container_node: P<Node>, prop_name: &str, site: P<Node>) {
        let container = self.checker.get_type_at_location(container_node);
        let container = self.checker.get_non_nullable_type(container);
        let prop = self.checker.get_property_of_type_exported(container, prop_name);
        if prop.is_none_or(structural) {
            self.structural_read(container_node, prop_name, prop.is_some());
        } else {
            self.push_structural_read(prop_name);
        }
        if let Some(prop) = prop {
            let keys = self.keys(prop);
            self.push_refs(keys, &[RefKind::Read], site, RefMeta::default());
        }
    }

    /// Records a read of the property `name` of `object` that names no class member. Through an interface or a
    /// type literal (`declared`), it reaches the fields `name` of the classes whose instances fit `object`'s type.
    /// Through anything else, it may reach any field `name`.
    ///
    /// A class's own constructor reading its parameter, as in `this.path = details.path`, copies a value into the
    /// field rather than reading the field, so that class is left out.
    fn structural_read(&mut self, object: P<Node>, name: &str, declared: bool) {
        self.push_structural_read(name);
        let target = self.checker.get_type_at_location(object);
        let target = self.checker.get_non_nullable_type(target);
        if !declared
            || self.facts.outside
            || target.flags().intersects(TypeFlags::Instantiable | TypeFlags::AnyOrUnknown)
        {
            if !self.facts.untyped_reads.contains(name) {
                self.facts.untyped_reads.insert(name.to_owned());
            }
            return;
        }
        let constructing = self.constructor_parameter_class(object);
        for field in self.class_fields(name) {
            if Some(field.class) != constructing
                && (field.generic || self.checker.is_type_assignable_to_exported(field.instance, target))
            {
                self.facts.fitted_reads.insert(field.key);
            }
        }
    }

    /// The class whose constructor declares `object` as a parameter, directly or by destructuring it.
    fn constructor_parameter_class(&mut self, object: P<Node>) -> Option<P<Node>> {
        let object = ast::skip_parentheses(object);
        let parameter = match object.kind() {
            Kind::Identifier => self.resolve_decl(object)?,
            Kind::ObjectBindingPattern => object.parent()?,
            _ => return None,
        };
        let constructor = parameter.parent().filter(|_| parameter.kind() == Kind::Parameter)?;
        if constructor.kind() != Kind::Constructor {
            return None;
        }
        constructor.parent()
    }

    fn class_fields(&mut self, name: &str) -> Vec<ClassField> {
        if self.cache.class_fields.is_none() {
            let fields = self.collect_class_fields();
            self.cache.class_fields = Some(fields);
        }
        self.cache.class_fields.as_ref().and_then(|fields| fields.get(name)).cloned().unwrap_or_default()
    }

    fn collect_class_fields(&mut self) -> BTreeMap<String, Vec<ClassField>> {
        let mut classes = Vec::new();
        for &file in self.files {
            collect_classes(file.as_node(), &mut classes);
        }
        let mut fields: BTreeMap<String, Vec<ClassField>> = BTreeMap::new();
        for class in classes {
            let Some(symbol) = class.symbol() else {
                continue;
            };
            let instance = self.checker.get_declared_type_of_symbol_exported(symbol);
            let generic = !class.type_parameters().is_empty();
            for field in instance_fields(class) {
                let Some(name) = field.name() else {
                    continue;
                };
                let name = ast::get_property_name_for_property_name_node(name);
                if let Some(key) = self.decl_key(field) {
                    fields.entry(name.to_string()).or_default().push(ClassField { class, instance, generic, key });
                }
            }
        }
        fields
    }

    pub(super) fn destructured(&mut self, element: P<Node>) {
        let Some(pattern) = element.parent().filter(|pattern| pattern.kind() == Kind::ObjectBindingPattern) else {
            return;
        };
        let data = element.as_binding_element();
        // `{ a, ...rest }` copies every other property, like a spread; `rest` names no property.
        if data.dot_dot_dot_token().is_some() {
            self.whole_read(pattern);
            return;
        }
        if let Some(name) = data.property_name().or(data.name())
            && matches!(name.kind(), Kind::Identifier | Kind::StringLiteral)
        {
            self.read_named_property(pattern, name.text(), name);
        }
    }

    pub(super) fn element_access(&mut self, access: P<Node>) {
        let data = access.as_element_access_expression();
        if let Some(name) = string_literal(data.argument_expression) {
            self.read_named_property(data.expression, name, data.argument_expression);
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
        let declared_here = owner.symbol().and_then(|symbol| self.symbol_decl_key(symbol)).is_some();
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
                self.handed_out(handed);
            }
            _ => {}
        }
    }

    /// Code outside the project may read all of a value of type `t`, and of the values it holds: the members of a
    /// union and the elements of an array, a tuple, a collection or a promise.
    fn handed_out(&mut self, t: P<Type>) {
        if let Some(cached) = self.cache.handed_out.get(&t) {
            self.facts.whole_reads.extend(cached.iter().cloned());
            return;
        }
        let mut keys = Vec::new();
        self.collect_handed_out(t, 0, &mut keys);
        keys.sort();
        keys.dedup();
        self.facts.whole_reads.extend(keys.iter().cloned());
        self.cache.handed_out.insert(t, keys);
    }

    fn collect_handed_out(&mut self, t: P<Type>, depth: u32, out: &mut Vec<SymbolKey>) {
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
        let parts = if flags.intersects(TypeFlags::UnionOrIntersection) {
            t.types()
        } else {
            self.collect_whole_read_type(t, out);
            self.reference_arguments(t)
        };
        for &part in parts {
            self.collect_handed_out(part, depth + 1, out);
        }
    }

    /// `value as T` passes a class instance off as another type, as in `new Http2Request() as unknown as
    /// ClientRequest`: code then reads its fields through `T`, which names none of them. A union such as
    /// `ChildProcess | Launched` passes off each of its classes.
    pub(super) fn asserted(&mut self, assertion: P<Node>) {
        let Some(operand) = assertion.expression() else {
            return;
        };
        let value = self.checker.get_type_at_location(operand);
        let value = self.checker.get_non_nullable_type(value);
        let target = self.checker.get_type_at_location(assertion);
        if value == target {
            return;
        }
        let parts = if value.flags().contains(TypeFlags::Union) { value.types() } else { std::slice::from_ref(&value) };
        let mut keys = Vec::new();
        for &part in parts {
            let instance = part.symbol().is_some_and(|symbol| symbol.flags().contains(SymbolFlags::Class))
                && part.object_flags().intersects(ObjectFlags::Class | ObjectFlags::Reference);
            if instance {
                self.collect_whole_read_type(part, &mut keys);
            }
        }
        self.facts.whole_reads.extend(keys);
    }

    pub(super) fn whole_read(&mut self, expression: P<Node>) {
        let t = self.checker.get_type_at_location(expression);
        let t = self.checker.get_non_nullable_type(t);
        let mut keys = Vec::new();
        self.collect_whole_read_type(t, &mut keys);
        self.facts.whole_reads.extend(keys);
    }

    fn collect_whole_read_type(&mut self, t: P<Type>, out: &mut Vec<SymbolKey>) {
        if let Some(alias) = t.alias().and_then(|alias| alias.symbol())
            && let Some(key) = self.symbol_decl_key(alias)
        {
            out.push(key);
        }
        if let Some(symbol) =
            t.symbol().filter(|symbol| symbol.flags().intersects(SymbolFlags::Class | SymbolFlags::Interface))
        {
            // `typeof C`, the class itself as in `expect(f).toThrow(C)`, holds no instance whose fields are read.
            let constructor = symbol.flags().contains(SymbolFlags::Class)
                && !t.object_flags().intersects(ObjectFlags::Class | ObjectFlags::Reference);
            if !constructor && let Some(key) = self.symbol_decl_key(symbol) {
                out.push(key);
            }
            return;
        }
        // For inferred Zod schema output types (`z.infer<typeof ConfigSchema>`), properties carry the
        // `PropertyAssignment` declarations inside the schema's object literal; mark the enclosing schema variable
        // as read whole when the parsed config object escapes to external code or is spread.
        if t.flags().contains(TypeFlags::Object) {
            for &prop in self.checker.get_properties_of_type_exported(t) {
                if let Some(&decl) = prop.declarations().first()
                    && decl.kind() == Kind::PropertyAssignment
                    && let Some(var_decl) = enclosing_top_level_var(decl)
                    && let Some(key) = self.decl_key(var_decl)
                {
                    out.push(key);
                    break;
                }
            }
        }
    }
}

fn collect_classes(node: P<Node>, classes: &mut Vec<P<Node>>) {
    node.for_each_child(&mut |child| {
        if child.kind() == Kind::ClassDeclaration {
            classes.push(child);
        }
        collect_classes(child, classes);
        false
    });
}

/// The non-private instance fields of a class, parameter properties included.
fn instance_fields(class: P<Node>) -> Vec<P<Node>> {
    let visible = |node: P<Node>| {
        !ast::has_syntactic_modifier(node, ModifierFlags::Private | ModifierFlags::Static)
            && node.name().is_some_and(|name| name.kind() != Kind::PrivateIdentifier)
    };
    let mut fields = Vec::new();
    for &member in class.members() {
        match member.kind() {
            Kind::PropertyDeclaration if visible(member) => fields.push(member),
            Kind::Constructor => fields.extend(
                member
                    .parameters()
                    .iter()
                    .copied()
                    .filter(|&param| ast::is_parameter_property_declaration(param, member) && visible(param)),
            ),
            _ => {}
        }
    }
    fields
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

fn enclosing_top_level_var(mut node: P<Node>) -> Option<P<Node>> {
    while let Some(parent) = node.parent() {
        if parent.kind() == Kind::VariableDeclaration {
            return is_top_level_var(parent).then_some(parent);
        }
        node = parent;
    }
    None
}

fn skip_parenthesized_ancestors(mut node: P<Node>) -> P<Node> {
    while let Some(parent) = node.parent()
        && parent.kind() == Kind::ParenthesizedExpression
    {
        node = parent;
    }
    node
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
    let target = skip_parenthesized_ancestors(reference);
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
