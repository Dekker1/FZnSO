//! FZnSO Protocol Library
//!
//! This crate defines an interface for the FZnSO protocol, which allows the
//! incremental usage of solvers that can solve decision and optimization
//! problems. The goal of the interface is to easily use different solvers in a
//! unified way, and to allow the dynamic loading of solver libraries.

/// Generate all required C ABI functions for a [`Solver`] type.
///
/// Invoke this macro once in the root of a `cdylib` crate to expose the solver
/// as a dynamically loaded library loadable by [`Library`]:
///
/// ```rust
/// use fznso::{Model, Solution, Solver, SolverType, Status, Value};
///
/// struct MySolution;
/// impl Solution for MySolution {
///     fn value(&self, _: usize) -> Value<'_> { todo!() }
///     fn statistic(&self, _: &str) -> Value<'_> { todo!() }
/// }
///
/// struct MySolver;
///
/// // What an instance can do.
/// impl Solver for MySolver {
///     type Solution<'s> = MySolution where MySolver: 's;
///     fn option_get(&self, _: &str) -> Value<'_> { todo!() }
///     fn option_set(&mut self, _: &str, _: Value<'_>) -> Result<(), String> { todo!() }
///     fn run<M, F, G, H>(
///         &mut self,
///         _model: &M,
///         _on_solution: &mut F,
///         // `None` means nobody is listening, so skip building diagnostics.
///         _on_message: Option<&mut G>,
///         // `None` means the caller never cancels, so skip polling.
///         _should_stop: Option<&H>,
///         // `true` means no run follows this one.
///         _final: bool,
///     ) -> Status
///     where
///         M: Model + Sync,
///         F: for<'s> FnMut(&'s MySolution) + Send,
///         G: FnMut(&str, Value<'_>) + Send,
///         H: Fn() -> bool + Send + Sync,
///     { todo!() }
/// }
///
/// // What the type declares. Every list defaults to empty, so a solver that
/// // supports nothing yet need only provide `new`.
/// impl SolverType for MySolver {
///     fn new() -> Self { MySolver }
/// }
///
/// fznso::fznso_export!(MySolver, "mysolver");
///
/// fn main() {}
/// ```
///
/// The second argument is the library's *name*: every exported symbol is named
/// `fznso_<name>_...` (for example `fznso_mysolver_solver_run`), so that
/// several solvers can be linked into one binary without their entry points
/// colliding.
///
/// **It must match the base name of the built library file** — `mysolver` for
/// `libmysolver.so` / `libmysolver.2.1.dylib` / `mysolver.dll` — so that
/// [`Library`] can recover it when loading. The rules a name must satisfy, and
/// where the version goes, are specified at
/// <https://fznso.minizinc.org/spec/naming-and-versioning/>.
///
/// A failing `option_set` or a `Status::Error` from `run` stores its message on
/// the solver instance, and the generated `fznso_<name>_solver_read_error`
/// returns it, so the caller sees the reason for the failure.
///
/// A panic escaping `option_set` or `run` is caught and reported the same way,
/// rather than unwinding into a caller that is not Rust — which would abort it.
/// That only works when the library is built with `panic = "unwind"`, the
/// default; a profile that sets `panic = "abort"` still aborts the application.
/// The solver instance is left however the panic left it, so an application
/// should free it rather than run it again.
#[macro_export]
macro_rules! fznso_export {
	($T:ty, $name:literal $(,)?) => {
		#[unsafe(export_name = concat!("fznso_", $name, "_abi_version"))]
		pub extern "C" fn fznso_abi_version() -> u32 {
			$crate::fznso_types::FZNSO_ABI_VERSION
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_constraint_list"))]
		pub extern "C" fn fznso_constraint_list() -> $crate::ConstraintList<'static> {
			<$T as $crate::SolverType>::constraint_list()
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_decision_list"))]
		pub extern "C" fn fznso_decision_list() -> $crate::TypeList<'static> {
			<$T as $crate::SolverType>::decision_list()
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_objective_list"))]
		pub extern "C" fn fznso_objective_list() -> $crate::ObjectiveList<'static> {
			<$T as $crate::SolverType>::objective_list()
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_option_list"))]
		pub extern "C" fn fznso_option_list() -> $crate::OptionList<'static> {
			<$T as $crate::SolverType>::option_list()
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_statistic_list"))]
		pub extern "C" fn fznso_statistic_list() -> $crate::StatisticList<'static> {
			<$T as $crate::SolverType>::statistic_list()
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_solver_create"))]
		pub extern "C" fn fznso_solver_create() -> *mut $crate::fznso_types::FznsoSolver {
			// The solver is boxed alongside a string that holds the most recent
			// error, so `fznso_solver_read_error` can return it, and a flag that
			// records whether a final run has started.
			let solver = <$T as $crate::SolverType>::new();
			let state: ::std::boxed::Box<($T, ::std::string::String, bool)> =
				::std::boxed::Box::new((solver, ::std::string::String::new(), false));
			::std::boxed::Box::into_raw(state) as *mut _
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_solver_free"))]
		pub unsafe extern "C" fn fznso_solver_free(solver: *mut $crate::fznso_types::FznsoSolver) {
			// SAFETY: the handle was produced by fznso_solver_create.
			unsafe {
				::std::mem::drop(::std::boxed::Box::from_raw(
					solver as *mut ($T, ::std::string::String, bool),
				))
			}
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_solver_option_get"))]
		pub unsafe extern "C" fn fznso_solver_option_get<'a>(
			solver: $crate::fznso_types::FznsoPtr<'a, $crate::fznso_types::FznsoSolver>,
			ident: $crate::fznso_types::FznsoStr<'_>,
		) -> $crate::Value<'a> {
			// SAFETY: the handle was produced by fznso_solver_create.
			let state: &($T, ::std::string::String, bool) = unsafe { &*solver.cast() };
			// SAFETY: the caller guarantees `ident` is valid UTF-8 for this call.
			let name = unsafe { ident.as_str() }.unwrap_or_default();
			<$T as $crate::Solver>::option_get(&state.0, name)
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_solver_statistic"))]
		pub unsafe extern "C" fn fznso_solver_statistic<'a>(
			solver: $crate::fznso_types::FznsoPtr<'a, $crate::fznso_types::FznsoSolver>,
			ident: $crate::fznso_types::FznsoStr<'_>,
		) -> $crate::Value<'a> {
			// SAFETY: the handle was produced by fznso_solver_create.
			let state: &($T, ::std::string::String, bool) = unsafe { &*solver.cast() };
			// SAFETY: the caller guarantees `ident` is valid UTF-8 for this call.
			let name = unsafe { ident.as_str() }.unwrap_or_default();
			<$T as $crate::Solver>::statistic(&state.0, name)
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_solver_option_set"))]
		pub unsafe extern "C" fn fznso_solver_option_set(
			solver: *mut $crate::fznso_types::FznsoSolver,
			ident: $crate::fznso_types::FznsoStr<'_>,
			value: $crate::Value<'_>,
		) -> bool {
			// SAFETY: the handle was produced by fznso_solver_create.
			let state: &mut ($T, ::std::string::String, bool) = unsafe { &mut *solver.cast() };
			// SAFETY: the caller guarantees `ident` is valid UTF-8 for this call.
			let name = unsafe { ident.as_str() }.unwrap_or_default();
			let result = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
				<$T as $crate::Solver>::option_set(&mut state.0, name, value)
			}))
			.unwrap_or_else(|payload| ::std::result::Result::Err($crate::panic_message(payload)));
			match result {
				::std::result::Result::Ok(()) => true,
				::std::result::Result::Err(message) => {
					state.1 = message;
					false
				}
			}
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_solver_read_error"))]
		pub unsafe extern "C" fn fznso_solver_read_error(
			solver: *mut $crate::fznso_types::FznsoSolver,
			context: *mut ::core::ffi::c_void,
			read_error: extern "C" fn(*mut ::core::ffi::c_void, $crate::fznso_types::FznsoStr<'_>),
		) {
			// SAFETY: the handle was produced by fznso_solver_create.
			let state: &($T, ::std::string::String, bool) = unsafe { &*solver.cast() };
			read_error(
				context,
				$crate::fznso_types::FznsoStr::from(state.1.as_str()),
			);
		}

		#[unsafe(export_name = concat!("fznso_", $name, "_solver_run"))]
		pub unsafe extern "C" fn fznso_solver_run(
			solver: *mut $crate::fznso_types::FznsoSolver,
			model: $crate::fznso_types::FznsoModelRef<'_>,
			context: *mut ::core::ffi::c_void,
			on_solution: extern "C" fn(
				*mut ::core::ffi::c_void,
				$crate::fznso_types::FznsoSolutionRef<'_>,
			),
			on_message: ::core::option::Option<
				extern "C" fn(
					*mut ::core::ffi::c_void,
					$crate::fznso_types::FznsoStr<'_>,
					$crate::Value<'_>,
				),
			>,
			should_stop: ::core::option::Option<extern "C" fn(*mut ::core::ffi::c_void) -> bool>,
			r#final: bool,
		) -> $crate::fznso_types::FznsoStatus {
			// SAFETY: the handle was produced by fznso_solver_create.
			let state: &mut ($T, ::std::string::String, bool) = unsafe { &mut *solver.cast() };
			// A final run may have left the solver in a state that only held for
			// that run, so no run may follow it.
			if state.2 {
				state.1 = ::std::string::String::from(
					"the solver was already run with `final` set, and cannot run again",
				);
				return $crate::fznso_types::FznsoStatus::FznsoError;
			}
			state.2 = r#final;
			let adapter = $crate::ModelRefAdapter::new(model);
			// Carry the consumer's raw `context` across the `Send` bounds on the
			// callbacks; see `SendCtx` for why that is sound.
			let context = $crate::SendCtx(context);
			// Both optional callbacks stay absent if the consumer passed null, so the
			// solver sees `None` and can skip the work rather than calling a sink
			// that discards. `stop` is `Fn`, not `FnMut`: the solver may poll it from
			// several threads at once.
			let mut message = on_message.map(|emit| {
				// Both parameters are annotated so the closure is higher-ranked over
				// the value's lifetime, which `Solver::run`'s bound requires.
				move |scope: &str, value: $crate::Value<'_>| {
					let context = context;
					emit(context.0, scope.into(), value)
				}
			});
			let stop = should_stop.map(|poll| {
				move || {
					let context = context;
					poll(context.0)
				}
			});
			let status = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
				<$T as $crate::Solver>::run(
					&mut state.0,
					&adapter,
					&mut move |sol| {
						// Rebind so the closure captures the whole `SendCtx`, not just
						// its `*mut c_void` field — edition-2021 disjoint capture would
						// otherwise grab the raw pointer directly and drop the `Send`
						// we added.
						let context = context;
						on_solution(context.0, $crate::solution_ref(sol))
					},
					message.as_mut(),
					stop.as_ref(),
					r#final,
				)
			}))
			.unwrap_or_else(|payload| $crate::Status::Error($crate::panic_message(payload)));
			match status {
				$crate::Status::Complete => $crate::fznso_types::FznsoStatus::FznsoComplete,
				$crate::Status::Incomplete => $crate::fznso_types::FznsoStatus::FznsoIncomplete,
				$crate::Status::Error(message) => {
					state.1 = message;
					$crate::fznso_types::FznsoStatus::FznsoError
				}
			}
		}
	};
}

mod library;
mod model;
mod solution;
mod solver;
mod value;

#[doc(hidden)]
pub use fznso_types;
use fznso_types::{
	FznsoAnnotationRef, FznsoConstraintIdx, FznsoConstraintList, FznsoConstraintType,
	FznsoDecisionIdx, FznsoObjective, FznsoObjectiveList, FznsoOption, FznsoOptionList,
	FznsoStatistic, FznsoStatisticList, FznsoStr, FznsoType, FznsoTypeBase, FznsoTypeList,
	FznsoValueKind, FznsoValueRef,
};
pub use rangelist::RangeList;

#[cfg(feature = "flatzinc-serde")]
pub use crate::model::flatzinc::FlatZincModel;
pub use crate::{
	library::{Discovered, Library, LoadError},
	model::{
		Annotation, ConstraintView, DecisionView, LayerView, Model, ObjectiveView, ann_ref,
		layered::{LayeredModel, OwnedAnnotation, OwnedValue},
	},
	solution::{DynSolution, Solution},
	solver::{
		DynSolver, IgnoredMessages, NoInterrupt, Solver, SolverType, dont_interrupt,
		ignore_messages,
	},
	value::{FloatRanges, IntRanges, ValueExt, ValueList, ValueView},
};
#[doc(hidden)]
pub use crate::{model::adapter::ModelRefAdapter, solution::solution_ref};

/// A reference to an annotation; see [`fznso_types::FznsoAnnotationRef`].
pub type AnnotationRef<'a> = FznsoAnnotationRef<'a>;
/// Index of a constraint; see [`fznso_types::FznsoConstraintIdx`].
pub type ConstraintIdx = FznsoConstraintIdx;
/// A list of constraint types; see [`fznso_types::FznsoConstraintList`].
pub type ConstraintList<'a> = FznsoConstraintList<'a>;
/// A single constraint type descriptor; see
/// [`fznso_types::FznsoConstraintType`].
pub type ConstraintType<'a> = FznsoConstraintType<'a>;
/// Index of a decision variable; see [`fznso_types::FznsoDecisionIdx`].
pub type DecisionIdx = FznsoDecisionIdx;
/// A single objective descriptor; see [`fznso_types::FznsoObjective`].
pub type Objective<'a> = FznsoObjective<'a>;
/// A list of objectives; see [`fznso_types::FznsoObjectiveList`].
pub type ObjectiveList<'a> = FznsoObjectiveList<'a>;
/// A single option descriptor; see [`fznso_types::FznsoOption`].
///
/// Named `OptionDef` rather than `Option` so that it does not shadow
/// [`std::option::Option`].
pub type OptionDef<'a> = FznsoOption<'a>;
/// A list of options; see [`fznso_types::FznsoOptionList`].
pub type OptionList<'a> = FznsoOptionList<'a>;
/// A borrowed UTF-8 string passed across the interface; see
/// [`fznso_types::FznsoStr`].
pub type Str<'a> = FznsoStr<'a>;
/// A single statistic descriptor; see [`fznso_types::FznsoStatistic`].
pub type Statistic<'a> = FznsoStatistic<'a>;
/// A list of statistics; see [`fznso_types::FznsoStatisticList`].
pub type StatisticList<'a> = FznsoStatisticList<'a>;

/// Status enumeration that represents the outcome of [`Solver::run`].
///
/// This is an extended version of [`fznso_types::FznsoStatus`], which does not
/// include the actual error message when an error occurs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Status {
	/// The solver explored the full search space.
	Complete,
	/// The solver stopped early (timeout or other termination).
	Incomplete,
	/// An error occurred; the string contains the error message.
	Error(String),
}
/// A value type descriptor; see [`fznso_types::FznsoType`].
pub type Type = FznsoType;
/// The base of a value type descriptor; see [`fznso_types::FznsoTypeBase`].
pub type TypeBase = FznsoTypeBase;
/// A list of value type descriptors; see [`fznso_types::FznsoTypeList`].
pub type TypeList<'a> = FznsoTypeList<'a>;
/// A reference to a value; see [`fznso_types::FznsoValueRef`].
pub type Value<'a> = FznsoValueRef<'a>;
/// Which payload a [`Value`] holds; see [`fznso_types::FznsoValueKind`].
///
/// Prefer matching on [`ValueView`], which carries the payload with it.
pub type ValueKind = FznsoValueKind;

/// The consumer's `context` pointer for the callbacks of `fznso_solver_run`,
/// made `Send` and `Sync`.
///
/// A raw pointer is neither by itself. The `Solver::run` threading contract
/// lets the solver forward a callback from any thread but never concurrently,
/// and the consumer guarantees its `context` is safe to use under that rule.
///
/// A closure must capture the whole wrapper, not its field: rebind it
/// (`let context = context;`) before reading `context.0`, or edition-2021
/// disjoint capture takes the raw pointer alone and loses `Send`.
///
/// Only reachable so that [`fznso_export`] and other hand-written entry
/// points can name it; there is no reason to use it otherwise.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct SendCtx(pub *mut std::ffi::c_void);

// SAFETY: upheld by the `Solver::run` threading contract, as above.
unsafe impl Send for SendCtx {}
// SAFETY: `should_stop` is the one callback the ABI allows to be polled
// concurrently, so the consumer guarantees its `context` tolerates being read
// from several threads at once — which is what `Sync` asserts here.
unsafe impl Sync for SendCtx {}

/// The error message for a panic caught by [`fznso_export`].
///
/// Only reachable so that [`fznso_export`] can name it in the code it
/// generates; there is no reason to call it directly.
#[doc(hidden)]
pub fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
	let detail = payload
		.downcast_ref::<&str>()
		.copied()
		.or_else(|| payload.downcast_ref::<String>().map(String::as_str));
	match detail {
		Some(detail) => format!("the solver panicked: {detail}"),
		None => "the solver panicked".to_owned(),
	}
}

impl From<Status> for fznso_types::FznsoStatus {
	fn from(s: Status) -> Self {
		match s {
			Status::Complete => fznso_types::FznsoStatus::FznsoComplete,
			Status::Incomplete => fznso_types::FznsoStatus::FznsoIncomplete,
			Status::Error(_) => fznso_types::FznsoStatus::FznsoError,
		}
	}
}

#[cfg(test)]
#[allow(
	missing_docs,
	unreachable_pub,
	reason = "the ABI entry points these tests drive are macro-generated, and are \
	          only `pub` within this private module"
)]
mod tests {
	//! Drives a solver through the C ABI that [`fznso_export`] generates.
	//!
	//! The generated entry points are plain `extern "C"` functions, so they can
	//! be called directly. That covers the opaque solver handle round trip, the
	//! model vtable, [`ModelRefAdapter`], the solution wrapper and the
	//! `on_solution` trampoline — everything except `libloading`, which
	//! `tests/dylib.rs` covers instead.

	use std::ffi;

	use fznso_types::{
		FznsoConstraintIdx, FznsoDecisionIdx, FznsoPtr, FznsoSolutionRef, FznsoStatus, FznsoStr,
	};

	use crate::{
		LayeredModel, Model, OwnedValue, Solution, Solver, SolverType, Status, Type, TypeBase,
		Value, model::model_ref,
	};

	/// A solution that reports a fixed assignment and one statistic.
	struct TestSolution {
		/// The value assigned to every decision variable.
		assignment: i64,
		/// The value reported for the `"nodes"` statistic.
		nodes: i64,
	}

	impl Solution for TestSolution {
		fn statistic(&self, name: &str) -> Value<'_> {
			match name {
				"nodes" => (&self.nodes).into(),
				_ => (&()).into(),
			}
		}

		fn value(&self, _decision_idx: usize) -> Value<'_> {
			(&self.assignment).into()
		}
	}

	/// A solver that ignores the model and emits two fixed solutions.
	struct TestSolver {
		/// Current value of the `"seed"` option.
		seed: i64,
	}

	impl Solver for TestSolver {
		type Solution<'s> = TestSolution;

		fn option_get(&self, name: &str) -> Value<'_> {
			match name {
				"seed" => (&self.seed).into(),
				_ => (&()).into(),
			}
		}

		fn option_set(&mut self, name: &str, value: Value<'_>) -> Result<(), String> {
			match name {
				"seed" => {
					self.seed = value.get_int();
					Ok(())
				}
				_ => Err(format!("unknown option {name}")),
			}
		}

		fn run<M, F, G, H>(
			&mut self,
			model: &M,
			on_solution: &mut F,
			on_message: Option<&mut G>,
			should_stop: Option<&H>,
			_final: bool,
		) -> Status
		where
			M: Model + Sync,
			F: for<'s> FnMut(&'s Self::Solution<'s>) + Send,
			G: FnMut(&str, Value<'_>) + Send,
			H: Fn() -> bool + Send + Sync,
		{
			if should_stop.is_some_and(|poll| poll()) {
				return Status::Incomplete;
			}
			let mut on_message = on_message;
			if let Some(emit) = &mut on_message {
				emit("warn", (&String::from("ignoring all constraints")).into());
			}
			// Read back through the model vtable, so the model handle is
			// exercised.
			assert_eq!(model.constraint_len(), 1);
			assert_eq!(model.constraint_ident(FznsoConstraintIdx(0)), "int_le");
			assert_eq!(model.decision_name(FznsoDecisionIdx(0)), Some("x"));
			assert_eq!(model.objective_ident(), "minimize");

			for i in 0..2 {
				on_solution(&TestSolution {
					assignment: self.seed + i,
					nodes: 42 + i,
				});
			}
			Status::Complete
		}
	}

	impl SolverType for TestSolver {
		fn new() -> Self {
			TestSolver { seed: 100 }
		}
	}

	crate::fznso_export!(TestSolver, "test_solver");

	/// What the two callbacks record. Both share the single `context` pointer
	/// the ABI provides, so they must agree on its type.
	#[derive(Default)]
	struct Collected {
		/// `(value, statistic)` per solution.
		solutions: Vec<(i64, i64)>,
		/// `(scope, payload)` per message.
		messages: Vec<(String, String)>,
	}

	/// Collects the scopes and payloads passed to the `on_message` callback.
	extern "C" fn collect_messages(ctx: *mut ffi::c_void, scope: FznsoStr<'_>, value: Value<'_>) {
		// SAFETY: `ctx` is the `&mut Collected` handed to `fznso_solver_run`.
		let out = unsafe { &mut *(ctx as *mut Collected) };
		// SAFETY: the scope is valid UTF-8 for the duration of this call.
		let scope = unsafe { scope.as_str() }.unwrap_or_default();
		out.messages
			.push((scope.to_owned(), value.get_string().to_owned()));
	}

	/// The `should_stop` thunk for a run that is never interrupted.
	extern "C" fn keep_going(_ctx: *mut ffi::c_void) -> bool {
		false
	}

	/// Collects the values passed to the `on_solution` callback.
	extern "C" fn collect(ctx: *mut ffi::c_void, sol: FznsoSolutionRef<'_>) {
		// SAFETY: `ctx` is the `&mut Collected` handed to `fznso_solver_run`.
		let out = unsafe { &mut *(ctx as *mut Collected) };
		let value = (sol.methods.value)(sol.data, 0).get_int();
		let stat = (sol.methods.statistic)(sol.data, FznsoStr::new("nodes")).get_int();
		out.solutions.push((value, stat));
	}

	/// A one-decision, one-constraint model with an objective.
	fn model() -> LayeredModel {
		let mut m = LayeredModel::default();
		let x = m.add_decision(
			Type::new(TypeBase::FznsoTypeBaseInt).decision(true),
			OwnedValue::IntSet(crate::RangeList::from(0_i64..=10)),
			Some("x".into()),
			false,
			true,
			vec![],
		);
		let _ = m.add_constraint(
			"int_le",
			vec![OwnedValue::Int(0), OwnedValue::Decision(x)],
			None,
			vec![],
		);
		m.set_objective(Some("minimize"), OwnedValue::Decision(x), vec![]);
		m
	}

	#[test]
	fn abi_round_trip_through_generated_entry_points() {
		let solver = fznso_solver_create();

		// Option round trip across the opaque solver handle.
		let name = FznsoStr::new("seed");
		// SAFETY: `solver` came from `fznso_solver_create`.
		let seed = unsafe { fznso_solver_option_get(FznsoPtr::new(solver), name) };
		assert_eq!(seed.get_int(), 100);
		// SAFETY: `solver` came from `fznso_solver_create`.
		assert!(unsafe { fznso_solver_option_set(solver, name, (&7_i64).into()) });
		// SAFETY: `solver` came from `fznso_solver_create`.
		let seed = unsafe { fznso_solver_option_get(FznsoPtr::new(solver), name) };
		assert_eq!(seed.get_int(), 7);

		// Unknown options are rejected rather than silently accepted.
		// SAFETY: `solver` came from `fznso_solver_create`.
		assert!(!unsafe {
			fznso_solver_option_set(solver, FznsoStr::new("nope"), (&1_i64).into())
		});

		let m = model();
		let mut out = Collected::default();
		// SAFETY: `solver` came from `fznso_solver_create`, and `out` outlives
		// the call.
		let status = unsafe {
			fznso_solver_run(
				solver,
				model_ref(&m),
				(&raw mut out) as *mut ffi::c_void,
				collect,
				Some(collect_messages),
				Some(keep_going),
				false,
			)
		};

		assert_eq!(status, FznsoStatus::FznsoComplete);
		assert_eq!(out.solutions, vec![(7, 42), (8, 43)]);
		assert_eq!(
			out.messages,
			vec![("warn".to_owned(), "ignoring all constraints".to_owned())]
		);

		// SAFETY: `solver` came from `fznso_solver_create` and is not used
		// after.
		unsafe { fznso_solver_free(solver) };
	}

	/// Stores the error message in the `String` behind `ctx`.
	extern "C" fn read_into(ctx: *mut ffi::c_void, message: FznsoStr<'_>) {
		// SAFETY: `ctx` is the `&mut String` handed to
		// `fznso_solver_read_error`.
		let out = unsafe { &mut *(ctx as *mut String) };
		// SAFETY: the message is valid UTF-8 for the duration of this call.
		unsafe { message.as_str() }
			.unwrap_or_default()
			.clone_into(out);
	}

	#[test]
	fn no_run_follows_a_final_run() {
		let solver = fznso_solver_create();
		let m = model();
		let run = |r#final| {
			let mut out = Collected::default();
			// SAFETY: `solver` came from `fznso_solver_create`, and `out`
			// outlives the call.
			unsafe {
				fznso_solver_run(
					solver,
					model_ref(&m),
					(&raw mut out).cast(),
					collect,
					None,
					None,
					r#final,
				)
			}
		};

		assert_eq!(run(false), FznsoStatus::FznsoComplete);
		assert_eq!(run(true), FznsoStatus::FznsoComplete);
		assert_eq!(run(false), FznsoStatus::FznsoError);

		let mut message = String::new();
		// SAFETY: `solver` came from `fznso_solver_create`, and `message`
		// outlives the call.
		unsafe { fznso_solver_read_error(solver, (&raw mut message).cast(), read_into) };
		assert_eq!(
			message,
			"the solver was already run with `final` set, and cannot run again"
		);

		// SAFETY: `solver` came from `fznso_solver_create` and is not used
		// after.
		unsafe { fznso_solver_free(solver) };
	}

	mod panics {
		//! A panic inside a solver reaches the caller as an error, not an
		//! abort.

		use std::ffi;

		use fznso_types::{FznsoStatus, FznsoStr};

		use crate::{Model, Solver, SolverType, Status, Value, model::model_ref};

		/// A solver that panics in every entry point that can fail.
		struct PanickingSolver;

		impl Solver for PanickingSolver {
			type Solution<'s> = super::TestSolution;

			fn option_get(&self, _: &str) -> Value<'_> {
				(&()).into()
			}

			fn option_set(&mut self, name: &str, _: Value<'_>) -> Result<(), String> {
				panic!("no option {name}")
			}

			fn run<M, F, G, H>(
				&mut self,
				_: &M,
				_: &mut F,
				_: Option<&mut G>,
				_: Option<&H>,
				_: bool,
			) -> Status
			where
				M: Model + Sync,
				F: for<'s> FnMut(&'s Self::Solution<'s>) + Send,
				G: FnMut(&str, Value<'_>) + Send,
				H: Fn() -> bool + Send + Sync,
			{
				panic!("out of cheese")
			}
		}

		impl SolverType for PanickingSolver {
			fn new() -> Self {
				PanickingSolver
			}
		}

		crate::fznso_export!(PanickingSolver, "panicking_solver");

		/// Stores the error message in the `String` behind `ctx`.
		extern "C" fn read_into(ctx: *mut ffi::c_void, message: FznsoStr<'_>) {
			// SAFETY: `ctx` is the `&mut String` handed to
			// `fznso_solver_read_error`.
			let out = unsafe { &mut *(ctx as *mut String) };
			// SAFETY: the message is valid UTF-8 for the duration of this call.
			unsafe { message.as_str() }
				.unwrap_or_default()
				.clone_into(out);
		}

		#[test]
		fn panics_are_reported_as_errors() {
			let solver = fznso_solver_create();
			let mut message = String::new();

			// SAFETY: `solver` came from `fznso_solver_create`.
			let set =
				unsafe { fznso_solver_option_set(solver, FznsoStr::new("seed"), (&1_i64).into()) };
			assert!(!set);
			// SAFETY: `solver` came from `fznso_solver_create`, and `message`
			// outlives the call.
			unsafe { fznso_solver_read_error(solver, (&raw mut message).cast(), read_into) };
			assert_eq!(message, "the solver panicked: no option seed");

			let m = super::model();
			let mut out = super::Collected::default();
			// SAFETY: `solver` came from `fznso_solver_create`, and `out`
			// outlives the call.
			let status = unsafe {
				fznso_solver_run(
					solver,
					model_ref(&m),
					(&raw mut out).cast(),
					super::collect,
					None,
					None,
					false,
				)
			};
			assert_eq!(status, FznsoStatus::FznsoError);
			// SAFETY: as above, for `message`.
			unsafe { fznso_solver_read_error(solver, (&raw mut message).cast(), read_into) };
			assert_eq!(message, "the solver panicked: out of cheese");

			// SAFETY: `solver` came from `fznso_solver_create` and is not used
			// after.
			unsafe { fznso_solver_free(solver) };
		}
	}
}
