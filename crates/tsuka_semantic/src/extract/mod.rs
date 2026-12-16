mod blocking;
mod classes;
mod clock;
mod clones;
mod config;
mod directives;
mod errors;
mod refs;
mod stubs;
mod types;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use tsrs_ast::{self as ast, FunctionFlags, Kind, ModifierFlags, Node, NodeFlags, SourceFile, Symbol, SymbolFlags};
use tsrs_checker::{Checker, Type};
use tsrs_core::P;

use crate::facts::{
    Arg, ArgValue, AsyncCallable, Call, CallEdge, FileFacts, Forward, Function, Location, Param, SymbolKey, Target,
    TypeName,
};
use crate::{is_own_source, relative};

#[derive(Default)]
pub(super) struct CheckerCache {
    checker_id: usize,
    decl_keys: BTreeMap<P<Node>, Option<SymbolKey>>,
    nullable_param: BTreeMap<P<Node>, bool>,
    type_names: BTreeMap<P<Type>, Option<TypeName>>,
    handed_out: BTreeSet<P<Type>>,
}

impl CheckerCache {
    const fn new() -> Self {
        Self {
            checker_id: 0,
            decl_keys: BTreeMap::new(),
            nullable_param: BTreeMap::new(),
            type_names: BTreeMap::new(),
            handed_out: BTreeSet::new(),
        }
    }

    fn reset_for(&mut self, checker_id: usize) {
        if self.checker_id != checker_id {
            self.checker_id = checker_id;
            self.decl_keys.clear();
            self.nullable_param.clear();
            self.type_names.clear();
            self.handed_out.clear();
        }
    }

    fn decl_key(&mut self, root: &str, declaration: P<Node>) -> Option<SymbolKey> {
        if let Some(cached) = self.decl_keys.get(&declaration) {
            return cached.clone();
        }
        let key = key_of_declaration(root, declaration);
        self.decl_keys.insert(declaration, key.clone());
        key
    }

    pub(super) fn nullable_param(&mut self, param: P<Node>, compute: impl FnOnce() -> bool) -> bool {
        if let Some(&cached) = self.nullable_param.get(&param) {
            return cached;
        }
        let value = compute();
        self.nullable_param.insert(param, value);
        value
    }

    pub(super) fn get_type_name(&self, t: P<Type>) -> Option<Option<TypeName>> {
        self.type_names.get(&t).cloned()
    }

    pub(super) fn insert_type_name(&mut self, t: P<Type>, name: Option<TypeName>) {
        self.type_names.insert(t, name);
    }

    pub(super) fn mark_handed_out(&mut self, t: P<Type>) -> bool {
        self.handed_out.insert(t)
    }
}

thread_local! {
    static CHECKER_CACHE: Cell<CheckerCache> = const { Cell::new(CheckerCache::new()) };
}

pub(crate) fn file_facts(
    root: &str,
    checker: &mut Checker,
    file: P<SourceFile>,
    public: &BTreeSet<SymbolKey>,
) -> FileFacts {
    let checker_id = std::ptr::from_ref(&*checker) as usize;
    CHECKER_CACHE.with(|cell| {
        let mut cache = cell.take();
        cache.reset_for(checker_id);
        let path = relative(root, file.file_name());
        let generated = is_generated(file) || is_generated_path(&path);
        let e2e = is_e2e_path(&path);
        let test_file = !e2e && is_test_filename(&path);
        let support = !generated && (e2e || (!test_file && is_support_path(&path)));
        let mut extractor = Extractor {
            root,
            file,
            checker,
            public,
            cache: &mut cache,
            facts: FileFacts {
                test: !generated && !support && (test_file || is_test_dir(&path)),
                support,
                generated,
                directives: if generated || support { Vec::new() } else { directives::directives(root, file) },
                path,
                ..FileFacts::default()
            },
            enclosing: None,
            enclosing_at: None,
            in_async: false,
            has_aliased_import: false,
            structural_reads_set: BTreeSet::new(),
            whole_reads_set: BTreeSet::new(),
        };
        file.as_node().for_each_child(&mut |child| {
            extractor.visit(child);
            false
        });
        extractor.facts.structural_reads = extractor.structural_reads_set.into_iter().collect();
        extractor.facts.whole_reads = extractor.whole_reads_set.into_iter().collect();
        let facts = extractor.facts;
        cell.set(cache);
        facts
    })
}

fn is_generated(file: P<SourceFile>) -> bool {
    let header = file.text().get(..tsrs_scanner::skip_trivia(file.text(), 0) as usize).unwrap_or("");
    header.contains("@generated") || header.contains("@ts-nocheck")
}

fn is_generated_path(path: &str) -> bool {
    path.split('/')
        .any(|segment| matches!(segment, "vendor" | "third_party" | "third-party" | "generated" | "__generated__"))
}

fn is_e2e_path(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    file_name.contains(".e2e.")
        || file_name.contains("-e2e.")
        || path.split('/').any(|segment| matches!(segment, "e2e" | "__e2e__"))
}

fn is_test_filename(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    file_name.contains(".test.")
        || file_name.contains(".spec.")
        || file_name.contains(".smoke.")
        || file_name.contains(".vitest.")
        || file_name.contains(".jest.")
}

fn is_test_dir(path: &str) -> bool {
    path.split('/').any(|segment| matches!(segment, "__tests__" | "test" | "tests"))
}

fn is_support_path(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    file_name.contains(".stories.")
        || file_name.contains(".test-helpers.")
        || file_name.contains(".test-utils.")
        || file_name.contains(".mock.")
        || file_name.contains(".mocks.")
        || file_name.contains(".fixture.")
        || file_name.contains(".fixtures.")
        || path.split('/').any(|segment| {
            matches!(
                segment,
                "storybook"
                    | "stories"
                    | "fixtures"
                    | "__fixtures__"
                    | "__mocks__"
                    | "mocks"
                    | "test-helpers"
                    | "test-utils"
                    | "bench"
                    | "benchmarks"
                    | "examples"
            )
        })
}

struct Extractor<'a> {
    root: &'a str,
    file: P<SourceFile>,
    checker: &'a mut Checker,
    public: &'a BTreeSet<SymbolKey>,
    cache: &'a mut CheckerCache,
    facts: FileFacts,
    enclosing: Option<SymbolKey>,
    enclosing_at: Option<Location>,
    in_async: bool,
    has_aliased_import: bool,
    structural_reads_set: BTreeSet<String>,
    whole_reads_set: BTreeSet<SymbolKey>,
}

impl Extractor<'_> {
    pub(super) fn is_production(&self) -> bool {
        !self.facts.test && !self.facts.support && !self.facts.generated
    }

    pub(super) fn loc(&self, node: P<Node>) -> Location {
        let start = token_pos_in(self.file, node);
        let end = node.end().expect_source("parsed nodes have source positions").max(start);
        self.span_loc(start, end)
    }

    pub(super) fn span_loc(&self, start: u32, end: u32) -> Location {
        let (line, column) = line_and_column(self.file, start);
        let (end_line, end_column) = line_and_column(self.file, end);
        Location { file: self.facts.path.clone(), line, column, end_line, end_column }
    }

    pub(super) fn decl_key(&mut self, declaration: P<Node>) -> Option<SymbolKey> {
        self.cache.decl_key(self.root, declaration)
    }

    pub(super) fn push_structural_read(&mut self, name: &str) {
        if !self.structural_reads_set.contains(name) {
            self.structural_reads_set.insert(name.to_owned());
        }
    }

    pub(super) fn push_whole_read(&mut self, key: SymbolKey) {
        self.whole_reads_set.insert(key);
    }

    fn visit(&mut self, node: P<Node>) {
        let prod = self.is_production();
        let mut entered: Option<(SymbolKey, Location)> = None;
        let mut entered_async: Option<bool> = None;
        match node.kind() {
            Kind::FunctionDeclaration if prod && node.body().is_some() => {
                entered = self.function(node, node).map(|key| (key, self.loc(node.name().unwrap_or(node))));
                entered_async = Some(is_async_fn(node));
            }
            Kind::VariableDeclaration if prod => {
                self.config_zod_schema(node);
                if let Some(function) = callee_function(node) {
                    entered = self.function(node, function).map(|key| (key, self.loc(node.name().unwrap_or(node))));
                    entered_async = Some(is_async_fn(function));
                }
            }
            Kind::ArrowFunction | Kind::FunctionExpression if prod => {
                // Only update async state for anonymous callbacks/closures not already entered via VariableDeclaration.
                let is_var_init = node.parent().is_some_and(|parent| {
                    parent.kind() == Kind::VariableDeclaration && parent.initializer() == Some(node)
                });
                if !is_var_init {
                    entered_async = Some(is_async_fn(node));
                }
            }
            Kind::CallExpression => {
                self.call(node);
                if prod {
                    self.blocking_call(node);
                    self.config_load_call(node);
                    self.promise_reject_call(node);
                    self.dot_catch_call(node);
                    self.null_check(node);
                }
                if self.facts.test {
                    self.test_call(node);
                }
            }
            Kind::NewExpression => self.new_expression(node),
            Kind::MethodDeclaration if prod => {
                self.body_shape(node, node);
                if node.body().is_some()
                    && let Some(key) = self.decl_key(node)
                {
                    let is_async = is_async_fn(node);
                    if is_async {
                        self.record_async_callable(&key, node);
                    }
                    entered = Some((key, self.loc(node.name().unwrap_or(node))));
                    entered_async = Some(is_async);
                }
            }
            Kind::PropertyAccessExpression if prod => self.null_check(node),
            Kind::Identifier | Kind::PrivateIdentifier => self.reference(node),
            Kind::ClassDeclaration => {
                self.class(node);
                if prod {
                    self.config_class(node);
                }
            }
            Kind::InterfaceDeclaration => {
                self.interface(node);
                if prod {
                    self.config_interface(node);
                }
            }
            Kind::TypeAliasDeclaration if prod => self.config_type_alias(node),
            Kind::AsExpression | Kind::TypeAssertionExpression if prod => self.config_load_assertion(node),
            Kind::ObjectLiteralExpression => self.contextually_typed(node),
            Kind::VariableStatement if prod => self.exported_variables(node),
            Kind::SpreadAssignment | Kind::SpreadElement | Kind::ForInStatement => {
                if let Some(expression) = node.expression() {
                    self.whole_read(expression);
                }
            }
            Kind::ElementAccessExpression => {
                self.element_access(node);
                if prod {
                    self.null_check(node);
                }
            }
            Kind::BindingElement => self.destructured(node),
            Kind::BinaryExpression => {
                self.name_compare(node);
                if prod {
                    self.null_check(node);
                }
                self.assigned_out(node);
            }
            Kind::IfStatement if prod => self.null_guard(node),
            Kind::NonNullExpression if prod => self.non_null_assertion(node),
            Kind::ImportDeclaration => self.import_declaration(node),
            Kind::ThrowStatement if prod => self.throw_statement(node),
            Kind::TryStatement if prod => self.try_statement(node),
            Kind::CaseClause => self.name_compare(node),
            _ => {}
        }
        let outer = entered.map(|(key, at)| (self.enclosing.replace(key), self.enclosing_at.replace(at)));
        let outer_async = entered_async.map(|flag| std::mem::replace(&mut self.in_async, flag));
        node.for_each_child(&mut |child| {
            self.visit(child);
            false
        });
        if let Some((outer_key, outer_at)) = outer {
            self.enclosing = outer_key;
            self.enclosing_at = outer_at;
        }
        if let Some(outer_async) = outer_async {
            self.in_async = outer_async;
        }
    }

    fn record_async_callable(&mut self, key: &SymbolKey, declaration: P<Node>) {
        let lower = key.name.to_ascii_lowercase();
        let is_startup_name = matches!(lower.as_str(), "main" | "bootstrap" | "init" | "start" | "run");
        self.facts.async_callables.push(AsyncCallable {
            key: key.clone(),
            at: self.loc(declaration.name().unwrap_or(declaration)),
            is_startup_name,
        });
    }

    fn function(&mut self, declaration: P<Node>, function: P<Node>) -> Option<SymbolKey> {
        let key = self.decl_key(declaration)?;
        let is_pub = self.public.contains(&key);
        let params =
            if is_pub { Vec::new() } else { own_params(function).iter().map(|&param| self.param(param)).collect() };
        let forward = self.forward(declaration, function);
        let returns = if is_pub { None } else { self.returns(function) };
        self.body_shape(declaration, function);
        self.stub(declaration, function, stubs::StubOwner::Free);
        if is_async_fn(function) && self.is_production() {
            self.record_async_callable(&key, declaration);
        }
        let decl_extent = (!is_pub || forward.is_some()).then(|| self.function_decl_extent(declaration)).flatten();
        let type_params = if is_pub { Vec::new() } else { self.type_params(function) };
        self.facts.functions.push(Function {
            at: self.loc(declaration.name().unwrap_or(declaration)),
            decl_extent,
            key: key.clone(),
            deprecated: ast::is_deprecated_declaration(declaration),
            type_params,
            params,
            forward,
            returns,
        });
        Some(key)
    }

    fn param(&mut self, param: P<Node>) -> Param {
        let data = param.as_parameter_declaration();
        let question_token = data.question_token();
        let initializer = data.initializer();
        let default = initializer.map(|value| source_text(value).to_string());
        let empty_object_default = default.as_deref().is_some_and(|text| text.trim() == "{}");
        let ambient_default = initializer.is_some_and(|value| !self.is_static_default(value))
            || ((question_token.is_some() || empty_object_default) && self.is_di_bag(param));
        let named = param.name().is_some_and(|name| name.kind() == Kind::Identifier);
        let type_node = param.type_node();
        let non_nullish_type =
            type_node.and_then(|node| types::strip_nullish_type_text(node).map(|text| (self.loc(node), text)));
        let default_tail = match (type_node, initializer) {
            (Some(type_node), Some(init)) => {
                let start = type_node.end().expect_source("parsed nodes have source positions");
                let end = init.end().expect_source("parsed nodes have source positions").max(start);
                Some(self.span_loc(start, end))
            }
            _ => None,
        };
        Param {
            key: if named { self.decl_key(param) } else { None },
            at: self.loc(param),
            default,
            ambient_default,
            rest: data.dot_dot_dot_token().is_some(),
            nullable: self.nullable_param(param),
            question: question_token.map(|token| self.loc(token)),
            non_nullish_type,
            default_tail,
        }
    }

    /// Full declaration span of a standalone function declaration or single-declarator variable statement.
    fn function_decl_extent(&self, declaration: P<Node>) -> Option<Location> {
        match declaration.kind() {
            Kind::FunctionDeclaration => {
                (!ast::has_syntactic_modifier(declaration, ModifierFlags::Default)).then(|| self.loc(declaration))
            }
            Kind::VariableDeclaration => {
                let list = declaration.parent().filter(|parent| parent.kind() == Kind::VariableDeclarationList)?;
                if list.as_variable_declaration_list().declarations.nodes().len() != 1 {
                    return None;
                }
                let statement = list.parent().filter(|parent| parent.kind() == Kind::VariableStatement)?;
                Some(self.loc(statement))
            }
            _ => None,
        }
    }

    /// The call this function's body consists of, if it passes every parameter on, unchanged and in order.
    /// Nested/local closures (such as DOM event listeners or React `useEffectEvent` wrappers) are left out.
    fn forward(&mut self, declaration: P<Node>, function: P<Node>) -> Option<Forward> {
        if ast::get_containing_function(declaration).is_some()
            || declaration.symbol().is_some_and(|symbol| symbol.declarations().len() > 1)
        {
            return None;
        }
        let call = self.single_forwarded_call(function)?;
        let callee = ast::skip_parentheses(call.expression()?);
        if !self.names_function(callee) {
            return None;
        }
        let callee_text = source_text(callee).to_string();
        let plain_identifier = callee.kind() == Kind::Identifier;
        let target = match self.resolve(callee).and_then(|symbol| self.callable_key(symbol)) {
            Some(key) => Target::Workspace(key),
            None => Target::External(callee_text.clone()),
        };
        Some(Forward { target, construct: call.kind() == Kind::NewExpression, callee_text, plain_identifier })
    }

    /// The single call or `new` expression that `function`'s body consists of (unwrapping `return` and `await`),
    /// if every parameter is passed unchanged and in order and the callee has an identical signature.
    pub(super) fn single_forwarded_call(&mut self, function: P<Node>) -> Option<P<Node>> {
        let body = function.body()?;
        let returned = if body.kind() == Kind::Block {
            let [statement] = body.statements() else {
                return None;
            };
            if !matches!(statement.kind(), Kind::ReturnStatement | Kind::ExpressionStatement) {
                return None;
            }
            statement.expression()?
        } else {
            body
        };
        let mut call = ast::skip_parentheses(returned);
        if call.kind() == Kind::AwaitExpression {
            call = ast::skip_parentheses(call.expression()?);
        }
        if !matches!(call.kind(), Kind::CallExpression | Kind::NewExpression) {
            return None;
        }
        if !self.params_match_args(function, call) {
            return None;
        }
        (self.same_signature(function, call) && !self.specializes(call)).then_some(call)
    }

    fn params_match_args(&mut self, function: P<Node>, call: P<Node>) -> bool {
        let params = own_params(function);
        let args = call.arguments();
        if params.len() != args.len() {
            return false;
        }
        for (&param, &arg) in params.iter().zip(args) {
            let data = param.as_parameter_declaration();
            if data.initializer().is_some() || param.name().is_none_or(|name| name.kind() != Kind::Identifier) {
                return false;
            }
            let passed = if data.dot_dot_dot_token().is_some() {
                if arg.kind() != Kind::SpreadElement {
                    return false;
                }
                let Some(inner) = arg.expression() else {
                    return false;
                };
                inner
            } else {
                arg
            };
            let passed = ast::skip_parentheses(passed);
            if passed.kind() != Kind::Identifier
                || self.checker.get_symbol_at_location_exported(passed) != param.symbol()
            {
                return false;
            }
        }
        true
    }

    /// Whether the call fixes a type argument of a generic callee to a concrete type, as typed hooks such as
    /// `useAppDispatch = () => useDispatch<AppDispatch>()` do: a direct call of the callee would not get that type.
    fn specializes(&mut self, call: P<Node>) -> bool {
        let signature = self.checker.get_resolved_signature_exported(call);
        let arguments = self.checker.get_type_arguments_for_resolved_signature(signature);
        arguments.into_iter().any(|argument| !self.opaque(argument, 0))
    }

    /// Whether `callee` is a plain name or a member of a namespace import, as opposed to a method of some value.
    fn names_function(&mut self, callee: P<Node>) -> bool {
        match callee.kind() {
            Kind::Identifier => true,
            Kind::PropertyAccessExpression => {
                callee.expression().and_then(|object| self.resolve(object)).is_some_and(|symbol| {
                    symbol.flags().intersects(SymbolFlags::ValueModule | SymbolFlags::NamespaceModule)
                })
            }
            _ => false,
        }
    }

    fn same_signature(&mut self, function: P<Node>, call: P<Node>) -> bool {
        let checker = &mut *self.checker;
        let own = checker.get_signature_from_declaration_exported(function);
        let called = checker.get_resolved_signature_exported(call);
        if own.parameters().len() != called.parameters().len()
            || own.min_argument_count() != called.min_argument_count()
            || own.has_rest_parameter() != called.has_rest_parameter()
        {
            return false;
        }
        for (&a, &b) in own.parameters().iter().zip(called.parameters()) {
            let a = checker.get_type_of_symbol_exported(a);
            let b = checker.get_type_of_symbol_exported(b);
            if !checker.is_type_identical_to(a, b) {
                return false;
            }
        }
        let a = checker.get_return_type_of_signature(own);
        let b = checker.get_return_type_of_signature(called);
        checker.is_type_identical_to(a, b)
    }

    fn call(&mut self, call: P<Node>) {
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        self.mutation(callee);
        let is_prop_access = callee.kind() == Kind::PropertyAccessExpression;
        let mut callee_sym: Option<Option<P<Symbol>>> = None;
        if let Some(from) = self.enclosing.clone()
            && self.is_production()
        {
            let target_sym = if is_prop_access {
                callee.name().and_then(|name| self.resolve(name))
            } else {
                let sym = self.resolve(callee);
                callee_sym = Some(sym);
                sym
            };
            if let Some(sym) = target_sym
                && let Some(to) = self.callable_or_method_key(sym)
            {
                let to_async = implementation(sym).and_then(callee_function_or_method).is_some_and(is_async_fn);
                self.facts.call_edges.push(CallEdge { from, to, to_async });
            }
        }
        let sym = match callee_sym {
            Some(sym) => sym,
            None => self.resolve(callee),
        };
        let resolved = sym.and_then(|symbol| Some((symbol, self.callable_key(symbol)?)));
        let Some((symbol, key)) = resolved else {
            self.pass_out(call);
            return;
        };
        if self.public.contains(&key) {
            self.facts.calls.push(Call {
                callee: key,
                from: self.enclosing.clone(),
                at: self.loc(call),
                args: Vec::new(),
                spread: false,
            });
            return;
        }
        let declaration = implementation(symbol);
        let params = declaration.and_then(callee_function).map_or(&[][..], own_params);
        let mut args = Vec::new();
        let mut spread = false;
        for (position, &arg) in call.arguments().iter().enumerate() {
            if arg.kind() == Kind::SpreadElement {
                spread = true;
                break;
            }
            args.push(self.argument(arg, params.get(position).copied()));
        }
        self.facts.calls.push(Call { callee: key, from: self.enclosing.clone(), at: self.loc(call), args, spread });
        if let Some(declaration) = declaration
            && let Some(generic) = self.generic_declaration(declaration)
            && !ast::is_node_descendant_of(call, generic)
        {
            self.instantiate(call, declaration, generic);
        }
    }

    fn argument(&mut self, arg: P<Node>, param: Option<P<Node>>) -> Arg {
        let value = self.arg_value(arg);
        let nullable = param.is_some_and(|param| self.nullable_param(param));
        let maybe_nullish = nullable && self.may_be_nullish(arg);
        let has_default = param.is_some_and(|param| param.as_parameter_declaration().initializer().is_some());
        let maybe_undefined = has_default && self.may_be_undefined(arg);
        Arg { value, maybe_nullish, maybe_undefined }
    }

    fn new_expression(&mut self, new: P<Node>) {
        self.pass_out(new);
        let Some(class) = new
            .expression()
            .and_then(|class| self.resolve(class))
            .and_then(|symbol| symbol.declarations().first().copied())
            .filter(|declaration| declaration.kind() == Kind::ClassDeclaration)
        else {
            return;
        };
        if let Some(generic) = self.generic_declaration(class)
            && !ast::is_node_descendant_of(new, generic)
            && self.decl_key(class).is_some_and(|k| !self.public.contains(&k))
        {
            self.instantiate(new, class, generic);
        }
    }

    /// Records the type arguments a call or `new` resolves to, inferred ones included.
    fn instantiate(&mut self, call: P<Node>, declaration: P<Node>, generic: P<Node>) {
        let signature = self.checker.get_resolved_signature_exported(call);
        let arguments = self.checker.get_type_arguments_for_resolved_signature(signature);
        self.instantiation(call, declaration, generic, arguments);
    }

    fn arg_value(&mut self, arg: P<Node>) -> ArgValue {
        let arg = ast::skip_parentheses(arg);
        if let Some(literal) = literal(arg) {
            return ArgValue::Literal(literal);
        }
        match arg.kind() {
            Kind::Identifier if arg.text() == "undefined" => ArgValue::Literal("undefined".into()),
            Kind::Identifier | Kind::PropertyAccessExpression => {
                match self.resolve(arg).and_then(|symbol| self.constant_key(symbol)) {
                    Some(key) => ArgValue::Constant { key, written: source_text(arg).to_string() },
                    None => ArgValue::Other,
                }
            }
            _ => ArgValue::Other,
        }
    }

    fn is_static_default(&mut self, node: P<Node>) -> bool {
        let node = ast::skip_parentheses(node);
        if literal(node).is_some() {
            return true;
        }
        match node.kind() {
            Kind::Identifier if node.text() == "undefined" => true,
            Kind::Identifier | Kind::PropertyAccessExpression => {
                self.resolve(node).and_then(|symbol| self.constant_key(symbol)).is_some()
            }
            Kind::PrefixUnaryExpression => self.is_static_default(node.as_prefix_unary_expression().operand),
            Kind::BinaryExpression => {
                let data = node.as_binary_expression();
                self.is_static_default(data.left) && self.is_static_default(data.right.get())
            }
            Kind::AsExpression | Kind::SatisfiesExpression => {
                node.expression().is_some_and(|operand| self.is_static_default(operand))
            }
            Kind::ArrayLiteralExpression => node
                .as_array_literal_expression()
                .elements
                .nodes()
                .iter()
                .all(|&element| element.kind() != Kind::SpreadElement && self.is_static_default(element)),
            Kind::ObjectLiteralExpression => {
                node.as_object_literal_expression().properties.nodes().iter().all(|&property| {
                    property.kind() == Kind::PropertyAssignment
                        && property.initializer().is_some_and(|value| self.is_static_default(value))
                })
            }
            _ => false,
        }
    }

    fn resolve(&mut self, node: P<Node>) -> Option<P<Symbol>> {
        let symbol = self.checker.get_symbol_at_location_exported(node)?;
        Some(resolve_alias(self.checker, symbol))
    }

    /// The key of a function the project declares, or of a class it declares, for `new`.
    fn callable_key(&mut self, symbol: P<Symbol>) -> Option<SymbolKey> {
        let &declaration = symbol.declarations().first()?;
        let callable = declaration.kind() == Kind::ClassDeclaration || callee_function(declaration).is_some();
        if callable { self.decl_key(declaration) } else { None }
    }

    /// The key of a project function, class, or class/interface method.
    pub(super) fn callable_or_method_key(&mut self, symbol: P<Symbol>) -> Option<SymbolKey> {
        let &declaration = symbol.declarations().first()?;
        let callable =
            matches!(declaration.kind(), Kind::ClassDeclaration | Kind::MethodDeclaration | Kind::MethodSignature)
                || callee_function(declaration).is_some();
        if callable { self.decl_key(declaration) } else { None }
    }

    /// The key of an enum member or of a module-level `const` that holds a literal. A `const` that holds an
    /// object is a dependency passed in, not a value.
    fn constant_key(&mut self, symbol: P<Symbol>) -> Option<SymbolKey> {
        let &declaration = symbol.declarations().first()?;
        let constant = match declaration.kind() {
            Kind::EnumMember => true,
            Kind::VariableDeclaration => {
                ast::get_combined_node_flags(declaration).contains(NodeFlags::Const)
                    && declaration.initializer().is_some_and(|value| literal(ast::skip_parentheses(value)).is_some())
                    && is_top_level_var(declaration)
            }
            _ => false,
        };
        if constant { self.decl_key(declaration) } else { None }
    }
}

pub(super) fn is_top_level_var(decl: P<Node>) -> bool {
    decl.parent()
        .and_then(|list| list.parent())
        .and_then(|statement| statement.parent())
        .is_some_and(|scope| scope.kind() == Kind::SourceFile)
}

/// The declaration of `symbol` that a call runs: the first with a body, past overload signatures.
fn implementation(symbol: P<Symbol>) -> Option<P<Node>> {
    let declarations = symbol.declarations();
    declarations
        .iter()
        .copied()
        .find(|declaration| declaration.kind() != Kind::FunctionDeclaration || declaration.body().is_some())
        .or_else(|| declarations.first().copied())
}

/// The parameters a call passes arguments to: all but a leading `this` parameter.
fn own_params(function: P<Node>) -> &'static [P<Node>] {
    let params = function.parameters();
    let has_this = params
        .first()
        .and_then(|param| param.name())
        .is_some_and(|name| name.kind() == Kind::Identifier && name.text() == "this");
    if has_this { &params[1..] } else { params }
}

/// The function a call of the declared name runs: a function declaration, or a variable that holds an arrow
/// function or a function expression.
fn callee_function(declaration: P<Node>) -> Option<P<Node>> {
    match declaration.kind() {
        Kind::FunctionDeclaration => Some(declaration),
        Kind::VariableDeclaration => declaration
            .initializer()
            .map(ast::skip_parentheses)
            .filter(|value| matches!(value.kind(), Kind::ArrowFunction | Kind::FunctionExpression)),
        _ => None,
    }
}

fn callee_function_or_method(declaration: P<Node>) -> Option<P<Node>> {
    if declaration.kind() == Kind::MethodDeclaration { Some(declaration) } else { callee_function(declaration) }
}

fn is_async_fn(node: P<Node>) -> bool {
    ast::get_function_flags(Some(node)).contains(FunctionFlags::Async)
}

/// A string, number, bigint, boolean or `null` literal, in canonical form.
fn literal(node: P<Node>) -> Option<String> {
    match node.kind() {
        Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral => Some(format!("{:?}", node.text())),
        Kind::NumericLiteral | Kind::BigIntLiteral | Kind::TrueKeyword | Kind::FalseKeyword | Kind::NullKeyword => {
            Some(source_text(node).to_string())
        }
        Kind::PrefixUnaryExpression
            if node.as_prefix_unary_expression().operator == Kind::MinusToken
                && matches!(
                    node.as_prefix_unary_expression().operand.kind(),
                    Kind::NumericLiteral | Kind::BigIntLiteral
                ) =>
        {
            Some(source_text(node).to_string())
        }
        _ => None,
    }
}

/// The text of a string literal, seen through parentheses and `as` or `satisfies`.
fn string_literal(node: P<Node>) -> Option<String> {
    let mut node = ast::skip_parentheses(node);
    while matches!(node.kind(), Kind::AsExpression | Kind::SatisfiesExpression) {
        node = ast::skip_parentheses(node.expression()?);
    }
    matches!(node.kind(), Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral).then(|| node.text().to_string())
}

/// Whether only declaration files, the lib's and those of packages, declare `symbol`.
fn declared_in_libs(symbol: P<Symbol>) -> bool {
    let declarations = symbol.declarations();
    !declarations.is_empty() && declarations.iter().all(|&declaration| in_declaration_file(declaration))
}

fn in_declaration_file(node: P<Node>) -> bool {
    ast::get_source_file_of_node(node).is_some_and(|file| file.is_declaration_file())
}

pub(crate) fn resolve_alias(checker: &mut Checker, symbol: P<Symbol>) -> P<Symbol> {
    if symbol.flags().contains(SymbolFlags::Alias) { checker.get_aliased_symbol(symbol) } else { symbol }
}

/// The key of the symbol `declaration` declares, taken from the symbol's first declaration so that every
/// reference to the symbol gets the same key. `None` outside the project's own sources.
pub(crate) fn key_of_declaration(root: &str, declaration: P<Node>) -> Option<SymbolKey> {
    let declaration =
        declaration.symbol().and_then(|symbol| symbol.declarations().first().copied()).unwrap_or(declaration);
    let file = ast::get_source_file_of_node(declaration)?;
    if !is_own_source(root, file) {
        return None;
    }
    let name = declaration.name();
    Some(SymbolKey {
        file: relative(root, file.file_name()),
        pos: token_pos_in(file, name.unwrap_or(declaration)),
        name: name.map_or("default", source_text).to_string(),
    })
}

fn token_pos_in(file: P<SourceFile>, node: P<Node>) -> u32 {
    tsrs_scanner::skip_trivia(file.text(), node.pos().expect_source("parsed nodes have source positions"))
}

fn source_file_of(node: P<Node>) -> P<SourceFile> {
    // korsai-ignore[panic-reachable-from-pub]: the extractor reaches nodes only through the source file it walks
    ast::get_source_file_of_node(node).expect("nodes of a program belong to a source file")
}

/// The text of `node`, without the trivia before it.
fn source_text(node: P<Node>) -> &'static str {
    let file = source_file_of(node);
    let start = token_pos_in(file, node) as usize;
    let end = (node.end().expect_source("parsed nodes have source positions") as usize).min(file.text().len());
    file.text().get(start..end).unwrap_or("")
}

/// The 1-based line and UTF-16 column of `pos`.
fn line_and_column(file: P<SourceFile>, pos: u32) -> (u32, u32) {
    let (line, column) = tsrs_scanner::get_ecma_line_and_utf16_character_of_position(&*file, pos);
    (line as u32 + 1, column + 1)
}
