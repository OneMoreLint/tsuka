use tsrs_ast::{self as ast, Kind, Node, Symbol, SymbolFlags};
use tsrs_checker::Type;
use tsrs_checker::types::{ContextFlags, ObjectFlags, TypeFlags};
use tsrs_core::P;

use super::{Extractor, key_of_declaration, location, resolve_alias, string_literal};
use crate::facts::{Import, Ref, RefKind, SymbolKey};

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

#[derive(Default)]
struct RefMeta {
    import: Import,
    from_class: Option<SymbolKey>,
    receiver: Option<SymbolKey>,
    fresh: bool,
    mapped_receiver: bool,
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
        let mut kinds = ref_kinds(identifier, if member { parent } else { identifier });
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

        // A project interface or type literal may describe a class's instances; a lib one describes lib objects.
        if member
            && (kinds.contains(&RefKind::Read) || kinds.contains(&RefKind::Call))
            && symbol.is_none_or(|symbol| {
                symbol.declarations().is_empty()
                    || symbol.declarations().iter().any(|&declaration| {
                        matches!(declaration.kind(), Kind::PropertySignature | Kind::MethodSignature)
                            && ast::get_source_file_of_node(declaration).is_some_and(|file| !file.is_declaration_file())
                    })
            })
        {
            self.facts.structural_reads.push(identifier.text().to_string());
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
        let mut meta = if member && kinds.contains(&RefKind::Write) {
            parent.expression().map(|object| self.member_write_meta(identifier, object)).unwrap_or_default()
        } else {
            let from_class = if member && (kinds.contains(&RefKind::Read) || kinds.contains(&RefKind::Call)) {
                self.class_around(identifier)
            } else {
                None
            };
            RefMeta { from_class, ..RefMeta::default() }
        };
        meta.import = import;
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
            let Some(ns_symbol) = self.checker.get_symbol_at_location_exported(object) else {
                return Import::None;
            };
            ns_symbol.declarations().first().copied().filter(|decl| decl.kind() == Kind::NamespaceImport)
        } else {
            raw_symbol.and_then(|symbol| symbol.declarations().first().copied()).filter(|decl| {
                matches!(
                    decl.kind(),
                    Kind::ImportSpecifier | Kind::NamespaceImport | Kind::ImportClause | Kind::ImportEqualsDeclaration
                )
            })
        };
        match binding {
            Some(decl) if ast::is_type_only_import_declaration(decl) => Import::Type,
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
        }
    }

    fn push_refs(&mut self, keys: Vec<SymbolKey>, kinds: &[RefKind], node: P<Node>, meta: RefMeta) {
        if keys.is_empty() {
            return;
        }
        let at = location(self.root, node);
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
                });
            }
        }
    }

    /// `Box<string>`, `ns.Box<string>` in a type, or `Base<string>` / `ns.Base<string>` after `extends`, instantiates
    /// a project generic.
    fn type_instantiation(&mut self, identifier: P<Node>, symbol: P<Symbol>) {
        let mut named = identifier;
        while let Some(parent) = named.parent() {
            let qualified = (parent.kind() == Kind::QualifiedName && parent.as_qualified_name().right == named)
                || (parent.kind() == Kind::PropertyAccessExpression && parent.name() == Some(named));
            if qualified {
                named = parent;
            } else {
                break;
            }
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
        let instance = self.checker.get_type_from_type_node_exported(reference);
        let arguments = self.checker.get_type_arguments_exported(instance).to_vec();
        self.instantiation(reference, declaration, generic, arguments);
    }

    /// `x == null`, `x === undefined`, `typeof x === "undefined"`, `x ?? y`, `x?.y`, `x?.[y]` or `x?.()` on a
    /// parameter.
    pub(super) fn null_check(&mut self, node: P<Node>) {
        let checked = match node.kind() {
            Kind::BinaryExpression => {
                let data = node.as_binary_expression();
                let (left, right) = (data.left, data.right.get());
                match data.operator_token.kind() {
                    Kind::QuestionQuestionToken => Some(left),
                    Kind::EqualsEqualsToken
                    | Kind::EqualsEqualsEqualsToken
                    | Kind::ExclamationEqualsToken
                    | Kind::ExclamationEqualsEqualsToken => {
                        if is_nullish(right) {
                            Some(left)
                        } else if is_nullish(left) {
                            Some(right)
                        } else {
                            [(left, right), (right, left)].into_iter().find_map(|(typeof_side, other)| {
                                let typeof_side = ast::skip_parentheses(typeof_side);
                                (typeof_side.kind() == Kind::TypeOfExpression
                                    && string_literal(other).as_deref() == Some("undefined"))
                                .then(|| typeof_side.expression())
                                .flatten()
                            })
                        }
                    }
                    _ => None,
                }
            }
            _ => node.question_dot_token().and(node.expression()),
        };
        let Some(checked) = checked.map(ast::skip_parentheses).filter(|checked| checked.kind() == Kind::Identifier)
        else {
            return;
        };
        let Some(&declaration) =
            self.checker.get_symbol_at_location_exported(checked).and_then(|symbol| symbol.declarations().first())
        else {
            return;
        };
        if declaration.kind() == Kind::Parameter
            && let Some(to) = key_of_declaration(self.root, declaration)
        {
            let at = location(self.root, node);
            self.facts.refs.push(Ref {
                to,
                kind: RefKind::NullCheck,
                import: Import::None,
                at,
                from_class: None,
                receiver: None,
                fresh: false,
                mapped_receiver: false,
            });
        }
    }

    /// The keys of a symbol's declarations. A property of a union type stands for the property of every member,
    /// so it has a key for each declaration.
    fn keys(&self, symbol: P<Symbol>) -> Vec<SymbolKey> {
        let mut keys: Vec<_> = symbol
            .declarations()
            .iter()
            .filter_map(|&declaration| key_of_declaration(self.root, declaration))
            .collect();
        keys.sort();
        keys.dedup();
        keys
    }

    fn class_around(&self, node: P<Node>) -> Option<SymbolKey> {
        ast::get_containing_class(node).and_then(|class| key_of_declaration(self.root, class))
    }

    /// The declared symbol of a property access receiver (`obj` in `obj.prop` or `ns.obj` in `ns.obj.prop`).
    fn receiver(&mut self, object: P<Node>) -> Option<SymbolKey> {
        let object = ast::skip_parentheses(object);
        let target = match object.kind() {
            Kind::Identifier => object,
            Kind::PropertyAccessExpression => object.name()?,
            _ => return None,
        };
        self.resolve(target)?.declarations().first().and_then(|&decl| key_of_declaration(self.root, decl))
    }

    /// Whether `object`'s non-nullable type is a mapped type (or a union of mapped types). Properties of mapped
    /// types inherit declarations from their source object or class without referring to an instance of it.
    fn is_mapped_receiver(&mut self, object: P<Node>) -> bool {
        let is_mapped = |ty: P<tsrs_checker::Type>| {
            ty.flags().intersects(TypeFlags::Object)
                && ty.object_flags().intersects(ObjectFlags::Mapped | ObjectFlags::ReverseMapped)
        };
        let raw = self.checker.get_type_at_location(object);
        let ty = self.checker.get_non_nullable_type(raw);
        if is_mapped(ty) {
            return true;
        }
        if ty.flags().intersects(TypeFlags::Union) {
            let constituents = ty.types();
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
        let keys = match context.kind() {
            Kind::TypeOperator => context.as_type_operator_node().operator == Kind::KeyOfKeyword,
            Kind::IndexedAccessType => context.as_indexed_access_type_node().object_type == outer,
            Kind::TypeReference => {
                let alias = context.as_type_reference_node().type_name;
                self.checker
                    .get_symbol_at_location_exported(alias)
                    .is_some_and(|symbol| symbol.flags().contains(SymbolFlags::TypeAlias))
            }
            _ => false,
        };
        if keys {
            return &[RefKind::Keys];
        }
        let made = match context.kind() {
            Kind::AsExpression | Kind::TypeAssertionExpression => context
                .expression()
                .is_some_and(|value| ast::skip_parentheses(value).kind() != Kind::ObjectLiteralExpression),
            Kind::CallExpression | Kind::NewExpression => context.type_arguments().contains(&outer),
            _ => false,
        };
        if made { &[RefKind::Implements] } else { &[RefKind::Type] }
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
        let Some(callee_name) = callee.name().filter(|name| MUTATORS.contains(&name.text())) else {
            return;
        };
        let collection_method = self.checker.get_symbol_at_location_exported(callee_name).is_some_and(|symbol| {
            symbol.declarations().iter().any(|&declaration| {
                declaration.parent().is_some_and(|owner| {
                    owner.kind() == Kind::InterfaceDeclaration
                        && owner.name().is_some_and(|name| COLLECTIONS.contains(&name.text()))
                        && ast::get_source_file_of_node(owner).is_some_and(|file| file.is_declaration_file())
                })
            })
        });
        let Some(receiver) = callee.expression().map(ast::skip_parentheses).filter(|_| collection_method) else {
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
        let (Some(name), Some(object)) = (access.name(), access.expression()) else {
            return;
        };
        let Some(symbol) = self.resolve(name) else {
            return;
        };
        let keys = self.keys(symbol);
        if keys.is_empty() {
            return;
        }
        let meta = self.member_write_meta(access, object);
        self.push_refs(keys, &[RefKind::Mutate], name, meta);
    }

    pub(super) fn destructured(&mut self, element: P<Node>) {
        if element.parent().is_none_or(|pattern| pattern.kind() != Kind::ObjectBindingPattern) {
            return;
        }
        let data = element.as_binding_element();
        if let Some(name) = data.property_name().or(data.name())
            && matches!(name.kind(), Kind::Identifier | Kind::StringLiteral)
        {
            self.facts.structural_reads.push(name.text().to_string());
        }
    }

    pub(super) fn element_access(&mut self, access: P<Node>) {
        let data = access.as_element_access_expression();
        if let Some(name) = string_literal(data.argument_expression) {
            self.facts.structural_reads.push(name);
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
            .is_some_and(|declaration| key_of_declaration(self.root, declaration).is_some());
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
        if depth > 4 {
            return;
        }
        let parts = if t.flags().intersects(TypeFlags::UnionOrIntersection) {
            t.types()
        } else {
            self.whole_read_type(t);
            if t.flags().contains(TypeFlags::Object) && t.object_flags().intersects(ObjectFlags::Reference) {
                self.checker.get_type_arguments_exported(t)
            } else {
                &[]
            }
        };
        for &part in parts {
            self.handed_out(part, depth + 1);
        }
    }

    pub(super) fn whole_read(&mut self, expression: P<Node>) {
        let read = self.checker.get_type_at_location(expression);
        let read = self.checker.get_non_nullable_type(read);
        self.whole_read_type(read);
    }

    fn whole_read_type(&mut self, read: P<Type>) {
        let declared = read
            .symbol()
            .filter(|symbol| symbol.flags().intersects(SymbolFlags::Class | SymbolFlags::Interface))
            .and_then(|symbol| symbol.declarations().first().copied())
            .and_then(|declaration| key_of_declaration(self.root, declaration));
        self.facts.whole_reads.extend(declared);
    }

    pub(super) fn name_compare(&mut self, node: P<Node>) {
        let is_name = |node: P<Node>| {
            let node = ast::skip_parentheses(node);
            node.kind() == Kind::PropertyAccessExpression && node.name().is_some_and(|name| name.text() == "name")
        };
        let compared = if node.kind() == Kind::CaseClause {
            let switch = node.parent().and_then(|block| block.parent());
            switch
                .and_then(|switch| switch.expression())
                .filter(|&value| is_name(value))
                .and_then(|_| node.expression())
                .and_then(string_literal)
        } else {
            let data = node.as_binary_expression();
            if !matches!(
                data.operator_token.kind(),
                Kind::EqualsEqualsEqualsToken
                    | Kind::EqualsEqualsToken
                    | Kind::ExclamationEqualsEqualsToken
                    | Kind::ExclamationEqualsToken
            ) {
                return;
            }
            if is_name(data.left) {
                string_literal(data.right.get())
            } else if is_name(data.right.get()) {
                string_literal(data.left)
            } else {
                None
            }
        };
        if let Some(compared) = compared {
            self.facts.name_compares.push(compared);
        }
    }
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
