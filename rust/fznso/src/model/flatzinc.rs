use std::{collections::HashMap, sync::Arc};

use flatzinc_serde::{
	Annotation as FznAnnotation, AnnotationArgument, AnnotationLiteral, Argument, Array, FlatZinc,
	Literal, Method, NamedRef, RangeList, Type, Variable,
};
use fznso_types::{
	FznsoDecisionIdx, FznsoFloatRange, FznsoIntRange, FznsoPtr, FznsoType, FznsoTypeBase,
	FznsoValue, FznsoValueKind, FznsoValueMethods, FznsoValueRef,
};

use crate::{
	AnnotationRef, ConstraintIdx, DecisionIdx, Value,
	model::{AnnWrapper, Annotation, Model},
};

/// The decision index of each variable, by the address of the variable.
///
/// FlatZinc refers to a variable by a shared pointer, and the interface refers
/// to it by its position in the model. Nothing in a `flatzinc_serde` structure
/// records that position, so this map is what turns one into the other in
/// constant time.
type VarIndex = HashMap<usize, FznsoDecisionIdx>;

/// A [`FlatZinc`] instance as a [`Model`].
///
/// The instance stays where it is: every value handed to a solver is read from
/// the borrowed [`FlatZinc`], and nothing in it is copied. What this type adds
/// is an index over it, built once by [`new`](Self::new):
///
/// - the decision index of each variable, because FlatZinc refers to a variable
///   by pointer and the interface by position;
/// - one small node for each list and each annotation, because a value is a
///   single pointer, and a list of variables has to reach that index from it;
/// - which variables the output section names.
///
/// Every accessor is then constant time and allocation-free. Building the
/// index is linear in the size of the instance.
///
/// The interface has no value kind for an annotation, so an annotation inside
/// another is handed over in one of two ways:
///
/// - a `seq_search` or a `warm_start_array` is replaced by the annotations it
///   wraps, in their order, so a solver sees `int_search(…)` and
///   `bool_search(…)` on the objective and never the `seq_search` around them;
/// - a bare identifier, such as `first_fail` in `int_search`, is a string.
///
/// Three things have no representation and are reported as the none value: any
/// other annotation with arguments inside another, a reference to a variable
/// that the instance does not declare, and a reference from an annotation to
/// an array that no longer exists.
#[derive(Debug)]
pub struct FlatZincModel<'a> {
	/// The instance every answer is read from.
	fzn: &'a FlatZinc<String>,
	/// The decision index of each variable.
	index: Arc<VarIndex>,
	/// Whether each variable is part of the output.
	in_solution: Vec<bool>,
	/// The node of each constraint argument that is a list, and `None` for one
	/// that is not; those of constraint `c` start at `arg_start[c]`.
	args: Vec<Option<List<Literal<String>>>>,
	/// Where the arguments of each constraint start in `args`.
	arg_start: Vec<usize>,
	/// The node of every annotation: those of the variables first, then those
	/// of the constraints, then those of the objective.
	///
	/// This is not one node for each annotation of the instance, because a
	/// `seq_search` or a `warm_start_array` is replaced by the annotations it
	/// wraps.
	anns: Vec<AnnNode>,
	/// Where the annotations of each owner start in `anns`, with one more
	/// entry for where those of the last owner end. The owners are the
	/// variables, then the constraints, then the objective.
	ann_start: Vec<usize>,
}

/// The node of an annotation: the annotation, and what its arguments need to
/// resolve.
#[derive(Debug)]
struct AnnNode {
	/// The decision index of each variable.
	index: Arc<VarIndex>,
	/// The annotation, borrowed from the instance of the [`FlatZincModel`]
	/// that owns this node.
	ann: *const FznAnnotation<String>,
	/// The node of each argument that is a list, by argument position. Empty
	/// if no argument is one.
	lists: Vec<Option<ArgList>>,
}

/// The node of an annotation argument that is a list.
#[derive(Debug)]
enum ArgList {
	/// A list written out in the annotation.
	Inline(List<AnnotationLiteral<String>>),
	/// A reference to an array.
	Named {
		/// The elements of `array`.
		list: List<Literal<String>>,
		/// What keeps those elements alive. The annotation holds the array
		/// weakly, and nothing obliges the instance to hold it at all.
		_array: Arc<Array<String>>,
	},
}

/// Something a list can hold, and that can be handed over as a [`Value`].
trait Element: 'static {
	/// The value of this element, resolving a variable through `index`.
	fn value<'a>(&'a self, index: &VarIndex) -> Value<'a>;
}

/// The node of a list: its elements, and the index that resolves the variables
/// among them.
///
/// A value is a single pointer. Pointing it at this node, and not at the
/// elements, is what lets an element that is a variable find its decision
/// index.
#[derive(Debug)]
struct List<T> {
	/// The decision index of each variable.
	index: Arc<VarIndex>,
	/// The elements, borrowed from the instance of the [`FlatZincModel`] that
	/// owns this node.
	items: *const [T],
}

/// The value of a reference to the variable at address `var`.
///
/// Only the address is used, so a weak reference is as good as a strong one. A
/// variable the instance does not declare has no decision index, and is
/// reported as none.
fn decision_value<'a>(index: &VarIndex, var: *const Variable<String>) -> Value<'a> {
	index
		.get(&var.addr())
		.map_or_else(none, |&decision| decision.into())
}

/// Build a [`Value`] for a float set, represented as a range list.
fn float_set_value(ranges: &RangeList<f64>) -> Value<'_> {
	extern "C" fn kind(_: FznsoPtr<'_, FznsoValue>) -> FznsoValueKind {
		FznsoValueKind::FznsoValueSetFloat
	}

	extern "C" fn len(val: FznsoPtr<'_, FznsoValue>) -> usize {
		// SAFETY: The data pointer stores `&RangeList<f64>`.
		let val: &RangeList<f64> = unsafe { &*val.cast() };
		val.iter().count()
	}

	extern "C" fn get_range_float(val: FznsoPtr<'_, FznsoValue>, index: usize) -> FznsoFloatRange {
		// SAFETY: The data pointer stores `&RangeList<f64>`.
		let val: &RangeList<f64> = unsafe { &*val.cast() };
		let range = val.iter().nth(index).unwrap();
		FznsoFloatRange {
			min: *range.start(),
			max: *range.end(),
		}
	}

	const METHODS: &FznsoValueMethods = &FznsoValueMethods {
		kind,
		len,
		get_range_float,
		..*FznsoValueRef::FZNSO_DEFAULT_VALUE_METHODS
	};

	FznsoValueRef {
		// SAFETY: The value is a reference to `RangeList<f64>`.
		data: FznsoPtr::from_ref(ranges),
		methods: METHODS,
	}
}

/// The annotations whose one argument is a list of annotations, and that say
/// nothing beyond the order of that list.
const WRAPPERS: [&str; 2] = ["seq_search", "warm_start_array"];

/// Add the node of `ann` to `anns`, or, for one of the [`WRAPPERS`], the nodes
/// of the annotations it wraps.
///
/// The interface has no value kind for an annotation, so the annotations
/// inside a wrapper cannot be handed over as its argument. They become
/// annotations of the owner in their own right, and their order, which is all
/// the wrapper said, is the order they are reported in. A wrapper inside
/// another is unwrapped the same way.
fn push_unwrapped(
	anns: &mut Vec<AnnNode>,
	ann: &FznAnnotation<String>,
	node: &impl Fn(&FznAnnotation<String>) -> AnnNode,
) {
	if let FznAnnotation::Call(call) = ann
		&& WRAPPERS.contains(&call.id.as_str())
		&& let [AnnotationArgument::Array(items)] = call.args.as_slice()
		// With anything else in the list, the wrapper is kept as it is
		// written.
		&& items
			.iter()
			.all(|item| matches!(item, AnnotationLiteral::Annotation(_)))
	{
		for item in items {
			if let AnnotationLiteral::Annotation(inner) = item {
				push_unwrapped(anns, inner, node);
			}
		}
	} else {
		anns.push(node(ann));
	}
}

/// The none value, at whatever lifetime the caller hands values out for.
fn none<'a>() -> Value<'a> {
	(&()).into()
}

/// Build a [`Value`] for an integer set, represented as a range list.
fn int_set_value(ranges: &RangeList<i64>) -> Value<'_> {
	extern "C" fn kind(_: FznsoPtr<'_, FznsoValue>) -> FznsoValueKind {
		FznsoValueKind::FznsoValueSetInt
	}

	extern "C" fn len(val: FznsoPtr<'_, FznsoValue>) -> usize {
		// SAFETY: The data pointer stores `&RangeList<i64>`.
		let val: &RangeList<i64> = unsafe { &*val.cast() };
		val.iter().count()
	}

	extern "C" fn get_range_int(val: FznsoPtr<'_, FznsoValue>, index: usize) -> FznsoIntRange {
		// SAFETY: The data pointer stores `&RangeList<i64>`.
		let val: &RangeList<i64> = unsafe { &*val.cast() };
		let range = val.iter().nth(index).unwrap();
		FznsoIntRange {
			min: *range.start(),
			max: *range.end(),
		}
	}

	const METHODS: &FznsoValueMethods = &FznsoValueMethods {
		kind,
		len,
		get_range_int,
		..*FznsoValueRef::FZNSO_DEFAULT_VALUE_METHODS
	};

	FznsoValueRef {
		// SAFETY: The value is a reference to `RangeList<i64>`.
		data: FznsoPtr::from_ref(ranges),
		methods: METHODS,
	}
}

impl Annotation for AnnNode {
	fn argument(&self, index: usize) -> Value<'_> {
		// SAFETY: `ann` points into the instance borrowed by the
		// `FlatZincModel` that owns this node, which outlives the node.
		let FznAnnotation::Call(call) = (unsafe { &*self.ann }) else {
			return none();
		};
		match call.args.get(index) {
			Some(AnnotationArgument::Literal(lit)) => lit.value(&self.index),
			Some(_) => match self.lists.get(index) {
				Some(Some(ArgList::Inline(list))) => list.value(),
				Some(Some(ArgList::Named { list, .. })) => list.value(),
				// A named array that no longer exists.
				_ => none(),
			},
			None => none(),
		}
	}

	fn argument_len(&self) -> usize {
		// SAFETY: as in `argument`.
		match unsafe { &*self.ann } {
			FznAnnotation::Atom(_) => 0,
			FznAnnotation::Call(call) => call.args.len(),
		}
	}

	fn ident(&self) -> &str {
		// SAFETY: as in `argument`.
		match unsafe { &*self.ann } {
			FznAnnotation::Atom(ident) => ident.as_str(),
			FznAnnotation::Call(call) => call.id.as_str(),
		}
	}
}

// SAFETY: A node only reads the instance its pointers borrow from, and that
// instance is shared immutably for as long as the node lives.
unsafe impl Send for AnnNode {}
// SAFETY: as for `Send`.
unsafe impl Sync for AnnNode {}

impl Element for AnnotationLiteral<String> {
	fn value<'a>(&'a self, index: &VarIndex) -> Value<'a> {
		match self {
			AnnotationLiteral::Int(i) => i.into(),
			AnnotationLiteral::Float(f) => f.into(),
			AnnotationLiteral::Bool(b) => b.into(),
			AnnotationLiteral::IntSet(set) => int_set_value(set),
			AnnotationLiteral::FloatSet(set) => float_set_value(set),
			AnnotationLiteral::String(s) => s.into(),
			AnnotationLiteral::Variable(var) => decision_value(index, var.as_ptr()),
			// A bare identifier, such as `first_fail`, parses as an annotation
			// without arguments, and its name is all there is to it.
			AnnotationLiteral::Annotation(FznAnnotation::Atom(ident)) => ident.into(),
			// The interface has no value kind for an annotation.
			AnnotationLiteral::Annotation(FznAnnotation::Call(_)) => none(),
		}
	}
}

impl<'a> FlatZincModel<'a> {
	/// Index `fzn`, so that it can be handed to a solver.
	///
	/// This is linear in the size of the instance and is the only place this
	/// type allocates. The instance is borrowed for as long as the model
	/// lives, so it cannot change underneath the index.
	pub fn new(fzn: &'a FlatZinc<String>) -> Self {
		let index: Arc<VarIndex> = Arc::new(
			fzn.variables
				.iter()
				.enumerate()
				.map(|(i, var)| (Arc::as_ptr(var).addr(), FznsoDecisionIdx(i)))
				.collect(),
		);

		let mut in_solution = vec![false; fzn.variables.len()];
		let mut mark = |var: &Arc<Variable<String>>| {
			if let Some(decision) = index.get(&Arc::as_ptr(var).addr()) {
				in_solution[decision.0] = true;
			}
		};
		for entry in &fzn.output {
			match entry {
				NamedRef::Variable(var) => mark(var),
				// The elements of an output array are usually variables the
				// compiler introduced, and they are reported all the same.
				NamedRef::Array(array) => {
					for lit in &array.contents {
						if let Literal::Variable(var) = lit {
							mark(var);
						}
					}
				}
			}
		}

		let list = |items: &[Literal<String>]| List {
			index: Arc::clone(&index),
			items: std::ptr::from_ref(items),
		};
		let mut args = Vec::new();
		let mut arg_start = Vec::with_capacity(fzn.constraints.len());
		for constraint in &fzn.constraints {
			arg_start.push(args.len());
			args.extend(constraint.args.iter().map(|arg| match arg {
				Argument::Array(items) => Some(list(items)),
				Argument::ArrayNamed(array) => Some(list(&array.contents)),
				Argument::Literal(_) => None,
			}));
		}

		let node = |ann: &FznAnnotation<String>| {
			let lists = match ann {
				FznAnnotation::Call(call)
					if call
						.args
						.iter()
						.any(|arg| !matches!(arg, AnnotationArgument::Literal(_))) =>
				{
					call.args
						.iter()
						.map(|arg| match arg {
							AnnotationArgument::Array(items) => Some(ArgList::Inline(List {
								index: Arc::clone(&index),
								items: std::ptr::from_ref(items.as_slice()),
							})),
							// The annotation holds the array weakly, so the
							// node takes a strong reference of its own. One
							// that is already dead has nothing to hand over.
							AnnotationArgument::ArrayNamed(array) => {
								array.upgrade().map(|array| ArgList::Named {
									list: list(&array.contents),
									_array: array,
								})
							}
							AnnotationArgument::Literal(_) => None,
						})
						.collect()
				}
				_ => Vec::new(),
			};
			AnnNode {
				index: Arc::clone(&index),
				ann: std::ptr::from_ref(ann),
				lists,
			}
		};
		let mut anns = Vec::new();
		let mut ann_start = Vec::with_capacity(fzn.variables.len() + fzn.constraints.len() + 2);
		let owners = fzn
			.variables
			.iter()
			.map(|var| &var.ann)
			.chain(fzn.constraints.iter().map(|constraint| &constraint.ann))
			.chain([&fzn.solve.ann]);
		for owner in owners {
			ann_start.push(anns.len());
			for ann in owner {
				push_unwrapped(&mut anns, ann, &node);
			}
		}
		ann_start.push(anns.len());

		Self {
			fzn,
			index,
			in_solution,
			args,
			arg_start,
			anns,
			ann_start,
		}
	}

	/// The owner number of constraint `con`; see
	/// [`owner_anns`](Self::owner_anns).
	fn constraint_owner(&self, con: ConstraintIdx) -> usize {
		assert!(con.0 < self.fzn.constraints.len());
		self.fzn.variables.len() + con.0
	}

	/// The owner number of `decision`; see [`owner_anns`](Self::owner_anns).
	fn decision_owner(&self, decision: DecisionIdx) -> usize {
		assert!(decision.0 < self.fzn.variables.len());
		decision.0
	}

	/// The owner number of the objective; see
	/// [`owner_anns`](Self::owner_anns).
	fn objective_owner(&self) -> usize {
		self.fzn.variables.len() + self.fzn.constraints.len()
	}

	/// The nodes of the annotations of `owner`: a variable by its index, then
	/// a constraint by its index, then the objective.
	fn owner_anns(&self, owner: usize) -> &[AnnNode] {
		&self.anns[self.ann_start[owner]..self.ann_start[owner + 1]]
	}
}

impl<'a> From<&'a FlatZinc<String>> for FlatZincModel<'a> {
	fn from(fzn: &'a FlatZinc<String>) -> Self {
		Self::new(fzn)
	}
}

impl Model for FlatZincModel<'_> {
	fn constraint_annotation(&self, con: ConstraintIdx, index: usize) -> AnnotationRef<'_> {
		AnnWrapper(&self.owner_anns(self.constraint_owner(con))[index]).into()
	}

	fn constraint_annotation_len(&self, con: ConstraintIdx) -> usize {
		if con.0 < self.fzn.constraints.len() {
			self.owner_anns(self.constraint_owner(con)).len()
		} else {
			0
		}
	}

	fn constraint_argument(&self, con: ConstraintIdx, index: usize) -> Value<'_> {
		let Some(constraint) = self.fzn.constraints.get(con.0) else {
			return none();
		};
		match constraint.args.get(index) {
			Some(Argument::Literal(lit)) => lit.value(&self.index),
			Some(_) => self.args[self.arg_start[con.0] + index]
				.as_ref()
				.map_or_else(none, List::value),
			None => none(),
		}
	}

	fn constraint_argument_len(&self, con: ConstraintIdx) -> usize {
		self.fzn
			.constraints
			.get(con.0)
			.map_or(0, |constraint| constraint.args.len())
	}

	fn constraint_defines(&self, con: ConstraintIdx) -> Option<DecisionIdx> {
		match self.fzn.constraints.get(con.0)?.defines.as_ref()? {
			NamedRef::Variable(var) => self.index.get(&Arc::as_ptr(var).addr()).copied(),
			// An array is not a decision, so it has no index to report.
			NamedRef::Array(_) => None,
		}
	}

	fn constraint_ident(&self, con: ConstraintIdx) -> &str {
		self.fzn
			.constraints
			.get(con.0)
			.map_or("", |constraint| constraint.id.as_str())
	}

	fn constraint_layer_end(&self, _: usize) -> usize {
		self.constraint_len()
	}

	fn constraint_len(&self) -> usize {
		self.fzn.constraints.len()
	}

	fn decision_annotation(&self, decision: DecisionIdx, index: usize) -> AnnotationRef<'_> {
		AnnWrapper(&self.owner_anns(self.decision_owner(decision))[index]).into()
	}

	fn decision_annotation_len(&self, decision: DecisionIdx) -> usize {
		self.owner_anns(self.decision_owner(decision)).len()
	}

	fn decision_defined(&self, decision: DecisionIdx) -> bool {
		self.fzn.variables[decision.0].defined
	}

	fn decision_domain(&self, decision: DecisionIdx) -> Value<'_> {
		match &self.fzn.variables[decision.0].ty {
			Type::Int(Some(set)) | Type::IntSet(Some(set)) => int_set_value(set),
			Type::Float(Some(set)) => float_set_value(set),
			Type::Bool | Type::Int(None) | Type::Float(None) | Type::IntSet(None) => none(),
		}
	}

	fn decision_in_solution(&self, decision: DecisionIdx) -> bool {
		// What the instance says has to be reported, which is not the same as
		// what the compiler did not introduce: a variable can be declared in
		// the model and still be left out of the output.
		self.in_solution[decision.0]
	}

	fn decision_layer_end(&self, _: usize) -> usize {
		self.decision_len()
	}

	fn decision_len(&self) -> usize {
		self.fzn.variables.len()
	}

	fn decision_name(&self, decision: DecisionIdx) -> Option<&str> {
		self.fzn
			.variables
			.get(decision.0)
			.map(|var| var.name.as_str())
	}

	fn decision_type(&self, decision: DecisionIdx) -> FznsoType {
		match &self.fzn.variables[decision.0].ty {
			Type::Bool => FznsoType::new(FznsoTypeBase::FznsoTypeBaseBool).decision(true),
			Type::Int(_) => FznsoType::new(FznsoTypeBase::FznsoTypeBaseInt).decision(true),
			Type::Float(_) => FznsoType::new(FznsoTypeBase::FznsoTypeBaseFloat).decision(true),
			Type::IntSet(_) => FznsoType::new(FznsoTypeBase::FznsoTypeBaseInt)
				.decision(true)
				.set(true),
		}
	}

	fn layer_len(&self) -> usize {
		1
	}

	fn layer_permanent(&self) -> usize {
		1
	}

	fn layer_redundant_index(&self, _: usize) -> usize {
		0
	}

	fn layer_redundant_len(&self) -> usize {
		0
	}

	fn layer_unchanged(&self) -> usize {
		0
	}

	fn objective_annotation(&self, index: usize) -> AnnotationRef<'_> {
		AnnWrapper(&self.owner_anns(self.objective_owner())[index]).into()
	}

	fn objective_annotation_len(&self) -> usize {
		self.owner_anns(self.objective_owner()).len()
	}

	fn objective_arg(&self) -> Value<'_> {
		match &self.fzn.solve.method {
			Method::Minimize(objective) | Method::Maximize(objective) => {
				objective.value(&self.index)
			}
			Method::Satisfy => none(),
		}
	}

	fn objective_ident(&self) -> &str {
		// FlatZinc optimizes an integer or a float, and the registry names the
		// strategy for the type as well as the direction.
		let float = |objective: &Literal<String>| match objective {
			Literal::Float(_) => true,
			Literal::Variable(var) => matches!(var.ty, Type::Float(_)),
			_ => false,
		};
		match &self.fzn.solve.method {
			Method::Satisfy => "",
			Method::Minimize(objective) if float(objective) => "float_minimize",
			Method::Minimize(_) => "int_minimize",
			Method::Maximize(objective) if float(objective) => "float_maximize",
			Method::Maximize(_) => "int_maximize",
		}
	}
}

impl<T: Element> List<T> {
	/// The vtable of a list of `T`.
	const METHODS: &'static FznsoValueMethods = &FznsoValueMethods {
		kind: Self::kind,
		len: Self::len,
		get_element: Self::get_element,
		..*FznsoValueRef::FZNSO_DEFAULT_VALUE_METHODS
	};

	/// Vtable thunk: the element at `index`.
	extern "C" fn get_element<'a>(
		val: FznsoPtr<'_, FznsoValue>,
		index: usize,
	) -> FznsoValueRef<'a> {
		// SAFETY: `value` stores a pointer to this node, which lives as long
		// as the `FlatZincModel` that owns it.
		let list: &'a Self = unsafe { &*val.cast() };
		// SAFETY: `items` borrows from the instance of that same model.
		let items: &'a [T] = unsafe { &*list.items };
		items[index].value(&list.index)
	}

	/// Vtable thunk: every such value is a list.
	extern "C" fn kind(_: FznsoPtr<'_, FznsoValue>) -> FznsoValueKind {
		FznsoValueKind::FznsoValueList
	}

	/// Vtable thunk: the number of elements.
	extern "C" fn len(val: FznsoPtr<'_, FznsoValue>) -> usize {
		// SAFETY: as in `get_element`.
		let list: &Self = unsafe { &*val.cast() };
		list.items.len()
	}

	/// This list as a [`Value`], borrowing this node.
	fn value(&self) -> Value<'_> {
		FznsoValueRef {
			data: FznsoPtr::from_ref(self),
			methods: Self::METHODS,
		}
	}
}

// SAFETY: A node only reads the instance its pointer borrows from, and that
// instance is shared immutably for as long as the node lives.
unsafe impl<T: Sync> Send for List<T> {}
// SAFETY: as for `Send`.
unsafe impl<T: Sync> Sync for List<T> {}

impl Element for Literal<String> {
	fn value<'a>(&'a self, index: &VarIndex) -> Value<'a> {
		match self {
			Literal::Int(i) => i.into(),
			Literal::Float(f) => f.into(),
			Literal::Bool(b) => b.into(),
			Literal::IntSet(set) => int_set_value(set),
			Literal::FloatSet(set) => float_set_value(set),
			Literal::String(s) => s.into(),
			Literal::Variable(var) => decision_value(index, Arc::as_ptr(var)),
		}
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use flatzinc_serde::{
		Annotation, AnnotationArgument, AnnotationCall, AnnotationLiteral, Argument, Array,
		Constraint, FlatZinc, Literal, Method, NamedRef, RangeList, SolveObjective, Type, Variable,
	};
	use fznso_types::{FznsoConstraintIdx, FznsoDecisionIdx, FznsoValueKind};

	use crate::{
		Model, Value,
		model::{ModelWrapper, adapter::ModelRefAdapter, flatzinc::FlatZincModel},
	};

	/// A variable named `name`, with no annotations.
	fn variable(name: &str, ty: Type) -> Variable<String> {
		Variable {
			name: name.into(),
			ty,
			ann: vec![],
			defined: false,
			introduced: false,
		}
	}

	/// The decision index `value` holds.
	fn decision(value: &Value<'_>) -> usize {
		assert_eq!(value.kind(), FznsoValueKind::FznsoValueDecision);
		value.get_decision().0
	}

	/// An instance that refers to its variables every way FlatZinc can: as a
	/// plain argument, inside a list, inside a named array, and from an
	/// annotation.
	fn instance() -> FlatZinc<String> {
		let y = Arc::new(variable("y", Type::Bool));
		let z = Arc::new(variable("z", Type::Int(None)));
		// `xs` is declared before `x` exists, so `x` is built around the
		// annotation that refers back to it.
		let xs = Arc::new(Array {
			name: "xs".into(),
			contents: vec![
				Literal::Variable(Arc::clone(&z)),
				Literal::Int(2),
				Literal::Variable(Arc::clone(&y)),
			],
			ann: vec![],
			defined: false,
			introduced: false,
		});
		let x = Arc::new(Variable {
			ann: vec![
				Annotation::Atom("output_var".into()),
				Annotation::Call(AnnotationCall {
					id: "hint".into(),
					args: vec![
						AnnotationArgument::ArrayNamed(Arc::downgrade(&xs)),
						AnnotationArgument::Array(vec![
							AnnotationLiteral::Variable(Arc::downgrade(&y)),
							AnnotationLiteral::String("text".into()),
							AnnotationLiteral::Annotation(Annotation::Atom("nested".into())),
						]),
						AnnotationArgument::Literal(AnnotationLiteral::Variable(Arc::downgrade(
							&z,
						))),
					],
				}),
			],
			..variable("x", Type::Int(Some(RangeList::from(1..=3))))
		});
		FlatZinc {
			variables: vec![Arc::clone(&x), Arc::clone(&y), Arc::clone(&z)],
			arrays: vec![Arc::clone(&xs)],
			constraints: vec![Constraint {
				id: "example".into(),
				args: vec![
					Argument::Literal(Literal::String("name".into())),
					Argument::Array(vec![Literal::Variable(Arc::clone(&x)), Literal::Int(5)]),
					Argument::ArrayNamed(Arc::clone(&xs)),
					Argument::Literal(Literal::Variable(Arc::clone(&y))),
				],
				defines: Some(NamedRef::Variable(Arc::clone(&z))),
				ann: vec![Annotation::Atom("domain".into())],
			}],
			output: vec![NamedRef::Variable(Arc::clone(&x)), NamedRef::Array(xs)],
			solve: SolveObjective {
				method: Method::Minimize(Literal::Variable(z)),
				ann: vec![Annotation::Atom("search".into())],
			},
			version: "1.0".into(),
		}
	}

	#[test]
	fn constraint_arguments_resolve() {
		let fzn = instance();
		let model = FlatZincModel::new(&fzn);
		let c = FznsoConstraintIdx(0);

		assert_eq!(model.constraint_ident(c), "example");
		assert_eq!(model.constraint_argument_len(c), 4);
		assert_eq!(model.constraint_argument(c, 0).get_string(), "name");

		// A variable inside a list written in place.
		let inline = model.constraint_argument(c, 1);
		assert_eq!(inline.kind(), FznsoValueKind::FznsoValueList);
		assert_eq!(inline.len(), 2);
		assert_eq!(decision(&inline.get_element(0)), 0);
		assert_eq!(inline.get_element(1).get_int(), 5);

		// A variable inside a named array.
		let named = model.constraint_argument(c, 2);
		assert_eq!(named.len(), 3);
		assert_eq!(decision(&named.get_element(0)), 2);
		assert_eq!(named.get_element(1).get_int(), 2);
		assert_eq!(decision(&named.get_element(2)), 1);

		assert_eq!(decision(&model.constraint_argument(c, 3)), 1);
		assert_eq!(model.constraint_defines(c), Some(FznsoDecisionIdx(2)));
		assert_eq!(decision(&model.objective_arg()), 2);
	}

	#[test]
	fn annotation_arguments_resolve() {
		let fzn = instance();
		let model = FlatZincModel::new(&fzn);
		let x = FznsoDecisionIdx(0);

		assert_eq!(model.decision_annotation_len(x), 2);
		assert_eq!(model.decision_annotation(x, 0).ident(), "output_var");
		let hint = model.decision_annotation(x, 1);
		assert_eq!(hint.ident(), "hint");
		let args: Vec<_> = hint.arguments().collect();
		assert_eq!(args.len(), 3);

		// A named array resolves to its contents, variables included.
		assert_eq!(args[0].kind(), FznsoValueKind::FznsoValueList);
		assert_eq!(args[0].len(), 3);
		assert_eq!(decision(&args[0].get_element(0)), 2);
		assert_eq!(args[0].get_element(1).get_int(), 2);

		assert_eq!(args[1].len(), 3);
		assert_eq!(decision(&args[1].get_element(0)), 1);
		assert_eq!(args[1].get_element(1).get_string(), "text");
		// A bare identifier inside an annotation is a string.
		assert_eq!(args[1].get_element(2).get_string(), "nested");

		assert_eq!(decision(&args[2]), 2);

		// The annotations of each owner are found at their own offset.
		assert_eq!(
			model
				.constraint_annotation(FznsoConstraintIdx(0), 0)
				.ident(),
			"domain"
		);
		assert_eq!(model.objective_annotation(0).ident(), "search");
	}

	/// An annotation that names `array`.
	fn names(array: &Arc<Array<String>>) -> Annotation<String> {
		Annotation::Call(AnnotationCall {
			id: "names".into(),
			args: vec![AnnotationArgument::ArrayNamed(Arc::downgrade(array))],
		})
	}

	#[test]
	fn an_array_outside_the_instance_stays_alive() {
		let array = Arc::new(Array {
			name: "loose".into(),
			contents: vec![Literal::Int(7)],
			ann: vec![],
			defined: false,
			introduced: false,
		});
		// The instance refers to the array without holding it.
		let mut fzn = instance();
		fzn.solve.ann = vec![names(&array)];

		let model = FlatZincModel::new(&fzn);
		drop(array);
		let arg = model.objective_annotation(0).arguments().next().unwrap();
		assert_eq!(arg.len(), 1);
		assert_eq!(arg.get_element(0).get_int(), 7);
	}

	#[test]
	fn a_dead_array_is_none() {
		let array = Arc::new(Array {
			name: "gone".into(),
			contents: vec![Literal::Int(7)],
			ann: vec![],
			defined: false,
			introduced: false,
		});
		let mut fzn = instance();
		fzn.solve.ann = vec![names(&array)];
		drop(array);

		let model = FlatZincModel::new(&fzn);
		let arg = model.objective_annotation(0).arguments().next().unwrap();
		assert_eq!(arg.kind(), FznsoValueKind::FznsoValueNone);
	}

	#[test]
	fn the_model_is_shareable() {
		/// `Solver::run` hands the model to a solver that may read it from
		/// several threads.
		fn assert_send_sync<T: Send + Sync>() {}
		assert_send_sync::<FlatZincModel<'_>>();
	}

	#[test]
	#[should_panic(expected = "index out of bounds")]
	fn an_annotation_index_stays_with_its_owner() {
		let fzn = instance();
		let model = FlatZincModel::new(&fzn);
		// `y` has no annotations; the next node belongs to the constraint.
		let _ = model.decision_annotation(FznsoDecisionIdx(1), 0);
	}

	#[test]
	fn wrappers_are_unwrapped() {
		/// An annotation `id(arg)`, as an element of a list of annotations.
		fn search(id: &str, arg: i64) -> AnnotationLiteral<String> {
			AnnotationLiteral::Annotation(Annotation::Call(AnnotationCall {
				id: id.into(),
				args: vec![AnnotationArgument::Literal(AnnotationLiteral::Int(arg))],
			}))
		}
		/// The wrapper `id` around `items`.
		fn wrap(id: &str, items: Vec<AnnotationLiteral<String>>) -> Annotation<String> {
			Annotation::Call(AnnotationCall {
				id: id.into(),
				args: vec![AnnotationArgument::Array(items)],
			})
		}

		let mut fzn = instance();
		fzn.solve.ann = vec![
			Annotation::Atom("first".into()),
			wrap(
				"seq_search",
				vec![
					search("int_search", 1),
					AnnotationLiteral::Annotation(wrap(
						"seq_search",
						vec![search("bool_search", 2)],
					)),
					search("int_search", 3),
				],
			),
			wrap(
				"warm_start_array",
				vec![search("warm_start", 4), search("warm_start", 5)],
			),
			// A wrapper that holds something other than annotations stays.
			wrap("seq_search", vec![AnnotationLiteral::Int(6)]),
			Annotation::Atom("last".into()),
		];
		let model = FlatZincModel::new(&fzn);

		let seen: Vec<_> = (0..model.objective_annotation_len())
			.map(|i| {
				let ann = model.objective_annotation(i);
				(
					ann.ident().to_owned(),
					ann.arguments()
						.next()
						.filter(|arg| arg.kind() == FznsoValueKind::FznsoValueInt)
						.map(|arg| arg.get_int()),
				)
			})
			.collect();
		assert_eq!(
			seen,
			[
				("first".to_owned(), None),
				("int_search".to_owned(), Some(1)),
				("bool_search".to_owned(), Some(2)),
				("int_search".to_owned(), Some(3)),
				("warm_start".to_owned(), Some(4)),
				("warm_start".to_owned(), Some(5)),
				("seq_search".to_owned(), None),
				("last".to_owned(), None),
			]
		);
		// The owners before the objective keep their own annotations.
		assert_eq!(model.decision_annotation_len(FznsoDecisionIdx(0)), 2);
		assert_eq!(
			model
				.constraint_annotation(FznsoConstraintIdx(0), 0)
				.ident(),
			"domain"
		);
	}

	#[test]
	fn the_objective_is_named_for_its_type() {
		let mut fzn = instance();
		assert_eq!(FlatZincModel::new(&fzn).objective_ident(), "int_minimize");

		let f = Arc::new(variable("f", Type::Float(None)));
		fzn.variables.push(Arc::clone(&f));
		fzn.solve.method = Method::Maximize(Literal::Variable(f));
		assert_eq!(FlatZincModel::new(&fzn).objective_ident(), "float_maximize");

		fzn.solve.method = Method::Satisfy;
		assert_eq!(FlatZincModel::new(&fzn).objective_ident(), "");
	}

	#[test]
	fn output_marks_decisions() {
		let fzn = instance();
		let model = FlatZincModel::new(&fzn);

		// `x` is named itself, and `y` and `z` through the output array.
		assert!((0..3).all(|i| model.decision_in_solution(FznsoDecisionIdx(i))));

		let mut fzn = fzn;
		fzn.output.truncate(1);
		let model = FlatZincModel::new(&fzn);
		assert!(model.decision_in_solution(FznsoDecisionIdx(0)));
		assert!(!model.decision_in_solution(FznsoDecisionIdx(1)));
		assert!(!model.decision_in_solution(FznsoDecisionIdx(2)));
	}

	#[test]
	fn values_cross_the_abi() {
		let fzn = instance();
		let model = FlatZincModel::new(&fzn);
		let abi = ModelRefAdapter::new(ModelWrapper(&model).into());

		let c = abi.constraints().next().unwrap();
		assert_eq!(decision(&c.argument(1).get_element(0)), 0);
		assert_eq!(decision(&c.argument(2).get_element(2)), 1);

		let x = abi.decision(FznsoDecisionIdx(0));
		let hint = x.annotations().nth(1).unwrap();
		assert_eq!(
			decision(&hint.arguments().next().unwrap().get_element(0)),
			2
		);
	}
}
