//! `RuleExecutionContext.executeRulesOnAST` and below: one traversal of the tree by one group of rules, every
//! rule at a node, then the children, then every rule's `after` at that node. A node replaced by a rule stops
//! the walk of its branch, and the `after` hooks of its ancestors and `afterLastNode` with it.

use std::ops::Deref;
use std::sync::atomic::Ordering;

use ktrs_ast::{Ast, NodeId};
use ktrs_syntax::SyntaxKind::{DUMMY_HOLDER, FILE};

use super::{EmitAndApprove, RuleExecutionException, VERIFY_VISITED_TYPES, execute, panic_message};
use crate::editorconfig::EditorConfig;
use crate::engine::position_in_text_locator::PositionInTextLocator;
use crate::engine::rule_dispatch::RuleDispatch;
use crate::engine::rule_panic::catch_rule_panic;
use crate::engine::suppression_locator::SuppressionLocator;
use crate::rule::{RuleId, RuleV2, TokenSet};

/// A rule of one traversal. `stopped_at` is the node sequence number current when the rule stopped:
/// it still sees the `after` hooks of nodes entered up to then, and no node entered later.
struct RuleInstance {
    rule: Box<dyn RuleV2>,
    stopped_at: Option<u64>,
    /// The rule's constant answers, asked once instead of at every visit.
    rule_id: RuleId,
    ignores_suppressions: bool,
    can_stop: bool,
    visited_types: Option<TokenSet>,
    visits_after: bool,
}

impl RuleInstance {
    fn new(rule: Box<dyn RuleV2>) -> RuleInstance {
        RuleInstance {
            rule_id: rule.rule_id(),
            ignores_suppressions: rule.ignores_ktlint_suppressions(),
            can_stop: rule.traversal_state().is_some(),
            visited_types: rule.visited_types(),
            visits_after: rule.visits_after_child_nodes(),
            rule,
            stopped_at: None,
        }
    }

    fn visits(&self, entry_seq: u64) -> bool {
        self.stopped_at.is_none_or(|s| s >= entry_seq)
    }

    fn note_stop(&mut self, seq: u64) {
        if self.can_stop && self.stopped_at.is_none() && self.rule.traversal_state().is_some_and(|t| t.is_stopped()) {
            self.stopped_at = Some(seq);
        }
    }
}

pub(super) struct TraversalParts<'a> {
    pub(super) ast: &'a mut Ast,
    pub(super) suppression_locator: &'a mut SuppressionLocator,
    pub(super) position_in_text_locator: &'a PositionInTextLocator,
    pub(super) lint_mode: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitChildNodesResult {
    Stop,
    Continue,
}

use VisitChildNodesResult::{Continue, Stop};

/// `executeRulesOnAST`: `beforeFirstNode` for all rules, the node walk, and `afterLastNode` for all rules
/// unless the walk was stopped.
pub(super) fn traverse<C: Deref<Target = EditorConfig>>(
    parts: TraversalParts<'_>,
    rules: Vec<Box<dyn RuleV2>>,
    rule_editor_config: &dyn Fn(&dyn RuleV2) -> C,
    emit_and_approve: &mut EmitAndApprove<'_>,
) -> Result<(), RuleExecutionException> {
    let mut rules: Vec<RuleInstance> = rules.into_iter().map(RuleInstance::new).collect();
    for r in &mut rules {
        execute(&mut *r.rule, |rule| {
            let editor_config = rule_editor_config(&*rule);
            rule.before_first_node(&editor_config)
        })?;
        r.note_stop(0);
    }
    let mut traversal = Traversal {
        ast: parts.ast,
        suppression_locator: parts.suppression_locator,
        position_in_text_locator: parts.position_in_text_locator,
        lint_mode: parts.lint_mode,
        emit_and_approve,
        children: Vec::new(),
        seq: 0,
        dispatch: RuleDispatch::new(rules.iter().map(|r| r.visits_after)),
    };
    let root = traversal.ast.root();
    let visit_child_nodes_result = traversal.execute_rules_on_node_recursively(root, &mut rules)?;
    if visit_child_nodes_result == Continue {
        for r in &mut rules {
            execute(&mut *r.rule, |rule| rule.after_last_node())?;
        }
    }
    Ok(())
}

struct Traversal<'a, 'e> {
    ast: &'a mut Ast,
    suppression_locator: &'a mut SuppressionLocator,
    position_in_text_locator: &'a PositionInTextLocator,
    lint_mode: bool,
    emit_and_approve: &'a mut EmitAndApprove<'e>,
    /// One stack of `getChildren(null)` snapshots for the whole walk, so it allocates nothing per node.
    children: Vec<NodeId>,
    seq: u64,
    dispatch: RuleDispatch,
}

impl Traversal<'_, '_> {
    /// The rules of the call are those with `visits(entry_seq)`: upstream's `rules.filter { shouldContinue… }`.
    fn execute_rules_on_node_recursively(
        &mut self,
        node: NodeId,
        rules: &mut [RuleInstance],
    ) -> Result<VisitChildNodesResult, RuleExecutionException> {
        self.seq += 1;
        let entry_seq = self.seq;
        if self.visit_before_child_nodes_for_all_rules(rules, node, entry_seq)? == Continue
            && self.visit_children_recursively(node, rules)? == Continue
            && self.visit_after_child_nodes_for_all_rules(rules, node, entry_seq)? == Continue
        {
            Ok(Continue)
        } else {
            Ok(Stop)
        }
    }

    /// A node is not replaced when its visit starts and a skipped or suppressed hook changes nothing, so
    /// upstream's check after every rule is only needed after a hook that ran.
    fn visit_before_child_nodes_for_all_rules(
        &mut self,
        rules: &mut [RuleInstance],
        node: NodeId,
        entry_seq: u64,
    ) -> Result<VisitChildNodesResult, RuleExecutionException> {
        let kind = self.ast.element_type(node);
        let verify = VERIFY_VISITED_TYPES.load(Ordering::Relaxed);
        let (start, len) = self.dispatch.rules_for(kind, rules.iter().map(|r| r.visited_types), verify);
        for position in start..start + len {
            let r = &mut rules[self.dispatch.rule_at(position)];
            if !r.visits(entry_seq) {
                continue;
            }
            if r.visited_types.is_none_or(|types| types.contains(kind)) {
                self.visit(node, r, true)?;
                if has_been_replaced(self.ast, node) {
                    return Ok(Stop);
                }
            } else if verify {
                self.verify_skipped_visit(node, r);
            }
        }
        Ok(Continue)
    }

    /// A stopped child does not keep its siblings from being visited.
    fn visit_children_recursively(
        &mut self,
        node: NodeId,
        rules: &mut [RuleInstance],
    ) -> Result<VisitChildNodesResult, RuleExecutionException> {
        let mut child_nodes_result = Continue;
        let start = self.children.len();
        self.ast.get_children(node, &mut self.children);
        let end = self.children.len();
        for i in start..end {
            let child_node = self.children[i];
            // Replaced while an earlier child was visited.
            if has_been_replaced(self.ast, child_node) || self.execute_rules_on_node_recursively(child_node, rules)? == Stop {
                child_nodes_result = Stop;
            }
        }
        self.children.truncate(start);
        Ok(child_nodes_result)
    }

    /// The children's visit may have replaced the node: upstream notices after the first rule's hook, which
    /// the engine skips for a rule without one.
    fn visit_after_child_nodes_for_all_rules(
        &mut self,
        rules: &mut [RuleInstance],
        node: NodeId,
        entry_seq: u64,
    ) -> Result<VisitChildNodesResult, RuleExecutionException> {
        for position in 0..self.dispatch.after.len() {
            let index = usize::from(self.dispatch.after[position]);
            if !rules[index].visits(entry_seq) {
                continue;
            }
            if has_been_replaced(self.ast, node) && rules[..index].iter().any(|r| r.visits(entry_seq)) {
                return Ok(Stop);
            }
            self.visit(node, &mut rules[index], false)?;
            if has_been_replaced(self.ast, node) {
                return Ok(Stop);
            }
        }
        if has_been_replaced(self.ast, node) && rules.iter().any(|r| r.visits(entry_seq)) {
            return Ok(Stop);
        }
        Ok(Continue)
    }

    /// Runs a hook that `visited_types` excludes and panics if it emits or edits the tree.
    fn verify_skipped_visit(&mut self, node: NodeId, r: &mut RuleInstance) {
        let (rule_id, kind) = (r.rule_id, self.ast.element_type(node));
        let modification_count = self.ast.modification_count();
        r.rule.before_visit_child_nodes(self.ast, node, &mut |_, _, message, _| {
            panic!("{rule_id}: visited_types misses {kind:?} (emitted {message:?})")
        });
        assert_eq!(
            self.ast.modification_count(),
            modification_count,
            "{rule_id}: visited_types misses {kind:?} (edited the tree)"
        );
    }

    /// `visitChildNodes(node, rule, autocorrectHandler, childNodesVisitor)`.
    fn visit(&mut self, node: NodeId, r: &mut RuleInstance, before: bool) -> Result<(), RuleExecutionException> {
        let root = self.ast.root();
        let rule_id = r.rule_id;
        let tree = self.ast.tree_root(node);
        let outcome = catch_rule_panic(|| {
            if !self.suppression_locator.suppress(self.ast, root, node, rule_id, r.ignores_suppressions) {
                let emit_and_approve = &mut *self.emit_and_approve;
                let mut emit = |ast: &Ast, offset: usize, message: &str, can_be_auto_corrected: bool| {
                    emit_and_approve(ast.utf16_offset(tree, offset), rule_id, message, can_be_auto_corrected)
                };
                if before {
                    r.rule.before_visit_child_nodes(self.ast, node, &mut emit);
                } else {
                    r.rule.after_visit_child_nodes(self.ast, node, &mut emit);
                }
            }
        });
        r.note_stop(self.seq);
        outcome.map_err(|payload| {
            // In format mode the node may not be in the original text, so no position is given.
            let (line, col) = if self.lint_mode {
                self.position_in_text_locator.locate(self.ast.utf16_offset(node, self.ast.start_offset(node)))
            } else {
                (0, 0)
            };
            RuleExecutionException { rule_id, about: r.rule.about(), line, col, cause: panic_message(payload) }
        })
    }
}

/// `ASTNode.hasBeenReplaced()`: without siblings and parent (or alone in a dummy holder), the node of the
/// original AST was replaced with a new one.
fn has_been_replaced(ast: &Ast, node: NodeId) -> bool {
    ast.element_type(node) != FILE
        && ast.tree_next(node).is_none()
        && ast.tree_prev(node).is_none()
        && ast.tree_parent(node).is_none_or(|parent| ast.element_type(parent) == DUMMY_HOLDER)
}
