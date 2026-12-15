use tsrs_ast::{self as ast, Kind, ModifierFlags, Node, NodeFlags};
use tsrs_checker::Type;
use tsrs_core::P;

use super::refs::COLLECTIONS;
use super::{Extractor, declared_in_libs, key_of_declaration, location, string_literal};
use crate::facts::{
    Class, ImplementsEntry, Interface, Member, MemberKind, MethodForward, SharedObject, SymbolKey, Variable,
};

// korsai-ignore[impl-away-from-type]: this module adds the extractor's methods for one topic
impl Extractor<'_> {
    pub(super) fn class(&mut self, class: P<Node>) {
        let (Some(key), Some(symbol)) = (key_of_declaration(self.root, class), class.symbol()) else {
            return;
        };
        let declared = self.checker.get_declared_type_of_symbol_exported(symbol);
        let mut supertypes = self.checker.get_base_types_exported(declared).to_vec();
        if let Some(clause) = ast::get_heritage_clause(class, Kind::ImplementsKeyword) {
            for &implemented in clause.as_heritage_clause().types().nodes() {
                supertypes.push(self.checker.get_type_from_type_node_exported(implemented));
            }
        }

        let mut members = Vec::new();
        for &member in class.members() {
            let kind = match member.kind() {
                Kind::PropertyDeclaration if !ast::has_syntactic_modifier(member, ModifierFlags::Ambient) => {
                    MemberKind::Field
                }
                Kind::MethodDeclaration => MemberKind::Method,
                Kind::GetAccessor | Kind::SetAccessor => MemberKind::Accessor,
                Kind::Constructor => {
                    for &param in member.parameters() {
                        if ast::is_parameter_property_declaration(param, member) {
                            members.extend(self.member(param, MemberKind::Field, &supertypes, Some((class, &key))));
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            members.extend(self.member(member, kind, &supertypes, Some((class, &key))));
        }

        let error = self.extends_error(declared, 0);
        let extends = self.extends(class).into_iter().next();
        let implements = self.implements_entries(class);
        self.facts.classes.push(Class {
            at: location(self.root, class.name().unwrap_or(class)),
            key,
            is_abstract: ast::has_syntactic_modifier(class, ModifierFlags::Abstract),
            module_level: class.parent().is_some_and(|parent| parent.kind() == Kind::SourceFile),
            extends,
            implements,
            error,
            decorated: ast::has_decorators(class),
            error_names: if error { assigned_names(class) } else { Vec::new() },
            type_params: self.type_params(class),
            members,
        });
    }

    pub(super) fn interface(&mut self, interface: P<Node>) {
        let Some(symbol) = interface.symbol().filter(|symbol| symbol.declarations().len() == 1) else {
            return;
        };
        if interface.flags().contains(NodeFlags::Ambient) {
            return;
        }
        let Some(key) = key_of_declaration(self.root, interface) else {
            return;
        };
        let declared = self.checker.get_declared_type_of_symbol_exported(symbol);
        let supertypes = self.checker.get_base_types_exported(declared).to_vec();
        let mut members = Vec::new();
        let mut callable = false;
        for &member in interface.members() {
            let kind = match member.kind() {
                Kind::PropertySignature => MemberKind::Field,
                Kind::MethodSignature => MemberKind::Method,
                Kind::GetAccessor | Kind::SetAccessor => MemberKind::Accessor,
                _ => {
                    callable = true;
                    continue;
                }
            };
            members.extend(self.member(member, kind, &supertypes, None));
        }
        let extends = self.extends(interface);
        self.facts.interfaces.push(Interface {
            at: location(self.root, interface.name().unwrap_or(interface)),
            decl_extent: location(self.root, interface),
            key,
            extends,
            callable,
            type_params: self.type_params(interface),
            members,
        });
    }

    /// The project declarations a class or an interface names in its `extends` clause.
    fn extends(&mut self, declaration: P<Node>) -> Vec<SymbolKey> {
        let Some(clause) = ast::get_heritage_clause(declaration, Kind::ExtendsKeyword) else {
            return Vec::new();
        };
        let mut keys = Vec::new();
        for &named in clause.as_heritage_clause().types().nodes() {
            keys.extend(self.heritage_target(named));
        }
        keys
    }

    fn implements_entries(&mut self, declaration: P<Node>) -> Vec<ImplementsEntry> {
        let Some(clause) = ast::get_heritage_clause(declaration, Kind::ImplementsKeyword) else {
            return Vec::new();
        };
        let clause_loc = location(self.root, clause);
        let types = clause.as_heritage_clause().types().nodes();
        let clause_len = types.len();
        let mut entries = Vec::new();
        for &named in types {
            if let Some(target) = self.heritage_target(named) {
                entries.push(ImplementsEntry {
                    target,
                    clause: clause_loc.clone(),
                    entry: location(self.root, named),
                    clause_len,
                });
            }
        }
        entries
    }

    fn heritage_target(&mut self, named: P<Node>) -> Option<SymbolKey> {
        let name = match named.kind() {
            Kind::TypeReference => Some(named.as_type_reference_node().type_name),
            _ => named.expression(),
        };
        let declared =
            name.and_then(|name| self.resolve(name)).and_then(|symbol| symbol.declarations().first().copied())?;
        key_of_declaration(self.root, declared)
    }

    fn member(
        &mut self,
        member: P<Node>,
        kind: MemberKind,
        supertypes: &[P<Type>],
        owner_class: Option<(P<Node>, &SymbolKey)>,
    ) -> Option<Member> {
        let name = member.name().filter(|name| name.kind() != Kind::ComputedPropertyName)?;
        let key = key_of_declaration(self.root, member)?;
        let is_private =
            name.kind() == Kind::PrivateIdentifier || ast::has_syntactic_modifier(member, ModifierFlags::Private);
        let is_protected = ast::has_syntactic_modifier(member, ModifierFlags::Protected);
        let is_static = ast::has_syntactic_modifier(member, ModifierFlags::Static);
        let decorated = ast::has_decorators(member);
        let text = ast::get_property_name_for_property_name_node(name);
        let inherited =
            supertypes.iter().any(|&supertype| self.checker.get_property_of_type_exported(supertype, &text).is_some());
        let returns_field = match kind {
            MemberKind::Method | MemberKind::Accessor => returns_field(member),
            MemberKind::Field => None,
        };
        if kind == MemberKind::Method
            && let Some((cls, cls_key)) = owner_class
        {
            self.stub(member, member, super::stubs::StubOwner::Method { class: cls, key: cls_key.clone(), inherited });
        }
        let delegates_to = if kind == MemberKind::Method
            && !is_private
            && !is_protected
            && !is_static
            && !decorated
            && !ast::has_syntactic_modifier(member, ModifierFlags::Abstract)
            && let Some((_, cls_key)) = owner_class
        {
            self.method_forward(cls_key, member)
        } else {
            None
        };
        let decl_extent = (member.kind() != Kind::Parameter).then(|| location(self.root, member));
        let pure_initializer =
            kind != MemberKind::Field || member.initializer().is_none_or(|init| self.is_pure_expr(init));
        Some(Member {
            key,
            at: location(self.root, name),
            kind,
            is_private,
            is_protected,
            is_static,
            decorated,
            inherited,
            returns_field,
            delegates_to,
            decl_extent,
            pure_initializer,
            is_override: ast::has_syntactic_modifier(member, ModifierFlags::Override),
        })
    }

    /// Detects a class method whose body is a single call `this.<field>.<method>(...params)` forwarding every
    /// parameter unchanged with identical signature to a method of a project class or interface.
    fn method_forward(&mut self, class_key: &SymbolKey, method: P<Node>) -> Option<MethodForward> {
        let call = self.single_forwarded_call(method)?;
        if call.kind() != Kind::CallExpression {
            return None;
        }
        let callee = ast::skip_parentheses(call.expression()?);
        if callee.kind() != Kind::PropertyAccessExpression {
            return None;
        }
        let target_method_node = callee.name()?;
        let field_access = ast::skip_parentheses(callee.expression()?);
        if field_access.kind() != Kind::PropertyAccessExpression
            || !field_access.expression().is_some_and(|obj| ast::skip_parentheses(obj).kind() == Kind::ThisKeyword)
        {
            return None;
        }
        let field_name = field_access.name()?;
        let field_decl = self.resolve(field_name)?.declarations().first().copied()?;
        let field_owner = ast::get_containing_class(field_decl).and_then(|c| key_of_declaration(self.root, c))?;
        if &field_owner != class_key {
            return None;
        }
        let field = key_of_declaration(self.root, field_decl)?;
        let target_decl = self.resolve(target_method_node)?.declarations().first().copied()?;
        let owner_node = target_decl
            .parent()
            .filter(|parent| matches!(parent.kind(), Kind::ClassDeclaration | Kind::InterfaceDeclaration))?;
        let target_owner = key_of_declaration(self.root, owner_node)?;
        let field_type = self.checker.get_type_at_location(field_access);
        let field_type = self.checker.get_non_nullable_type(field_type);
        let specializes_owner = self.reference_arguments(field_type).iter().any(|&arg| !self.opaque(arg, 0));
        Some(MethodForward {
            field,
            target_owner,
            target_method: target_method_node.text().to_owned(),
            specializes_owner,
        })
    }

    fn extends_error(&mut self, class: P<Type>, depth: u32) -> bool {
        if depth > 32 {
            return false;
        }
        for base in self.checker.get_base_types_exported(class).to_vec() {
            let Some(symbol) = base.symbol() else {
                continue;
            };
            if symbol.name() == "Error" && declared_in_libs(symbol) {
                return true;
            }
            let declared = self.checker.get_declared_type_of_symbol_exported(symbol);
            if self.extends_error(declared, depth + 1) {
                return true;
            }
        }
        false
    }

    /// Exported module-level variables that other modules can change: `let` and `var` by assignment, a `const`
    /// object, array or collection through its contents.
    pub(super) fn exported_variables(&mut self, statement: P<Node>) {
        let at_top = statement.parent().is_some_and(|parent| parent.kind() == Kind::SourceFile);
        if !at_top || !ast::has_syntactic_modifier(statement, ModifierFlags::Export) {
            return;
        }
        let list = statement.as_variable_statement().declaration_list.get();
        let declarations = list.as_variable_declaration_list().declarations.nodes();
        let single_decl_extent = (declarations.len() == 1).then(|| location(self.root, statement));
        for &declaration in declarations {
            let Some(name) = declaration.name().filter(|name| name.kind() == Kind::Identifier) else {
                continue;
            };
            let Some(key) = key_of_declaration(self.root, declaration) else {
                continue;
            };
            let at = location(self.root, name);
            if !ast::get_combined_node_flags(declaration).intersects(NodeFlags::Constant) {
                let pure_initializer = declaration.initializer().is_none_or(|init| self.is_pure_expr(init));
                self.facts.mutable_exports.push(Variable {
                    key,
                    at,
                    decl_extent: single_decl_extent.clone(),
                    pure_initializer,
                });
                continue;
            }
            let Some(value) = declaration.initializer().map(ast::skip_parentheses) else {
                continue;
            };
            let properties = match value.kind() {
                Kind::ObjectLiteralExpression => value
                    .as_object_literal_expression()
                    .properties
                    .nodes()
                    .iter()
                    .filter(|property| property.kind() == Kind::PropertyAssignment)
                    .filter_map(|&property| key_of_declaration(self.root, property))
                    .collect(),
                Kind::ArrayLiteralExpression => Vec::new(),
                Kind::NewExpression if constructs_collection(value) => Vec::new(),
                _ => continue,
            };
            self.facts.shared_objects.push(SharedObject { key, at, properties });
        }
    }
}

/// `new Map()` and the like.
fn constructs_collection(new: P<Node>) -> bool {
    new.expression()
        .map(ast::skip_parentheses)
        .is_some_and(|class| class.kind() == Kind::Identifier && COLLECTIONS.contains(&class.text()))
}

/// If `method` is a single `return this.field;` statement, returns `field`.
fn returns_field(method: P<Node>) -> Option<String> {
    let [statement] = method.body()?.statements() else {
        return None;
    };
    if statement.kind() != Kind::ReturnStatement {
        return None;
    }
    this_member(ast::skip_parentheses(statement.expression()?))
}

/// The name of the member that `this.name` reads.
fn this_member(node: P<Node>) -> Option<String> {
    let on_this = node.kind() == Kind::PropertyAccessExpression
        && node.expression().is_some_and(|object| object.kind() == Kind::ThisKeyword);
    if !on_this {
        return None;
    }
    node.name().map(|name| name.text().to_string())
}

/// String literals that a class assigns to `name`, in a property initializer or in its constructor.
fn assigned_names(class: P<Node>) -> Vec<String> {
    let mut names = Vec::new();
    for &member in class.members() {
        match member.kind() {
            Kind::PropertyDeclaration
                if member.name().is_some_and(|name| {
                    matches!(name.kind(), Kind::Identifier | Kind::StringLiteral) && name.text() == "name"
                }) =>
            {
                names.extend(member.initializer().and_then(string_literal));
            }
            Kind::Constructor => {
                let statements = member.body().map_or(&[][..], |body| body.statements());
                names.extend(statements.iter().filter_map(|&statement| assigned_name(statement)));
            }
            _ => {}
        }
    }
    names
}

/// The string literal in a `this.name = "..."` statement.
fn assigned_name(statement: P<Node>) -> Option<String> {
    if statement.kind() != Kind::ExpressionStatement {
        return None;
    }
    let assignment = statement.expression().filter(|assignment| assignment.kind() == Kind::BinaryExpression)?;
    let data = assignment.as_binary_expression();
    if data.operator_token.kind() != Kind::EqualsToken || this_member(data.left).as_deref() != Some("name") {
        return None;
    }
    string_literal(data.right.get())
}
