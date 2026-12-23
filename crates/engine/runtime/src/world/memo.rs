use super::*;

/// Group one deferred child. Reuse its last resolved subtree when the dependency,
/// enclosing scope, theme and observer inputs match. Include all captured data,
/// including message mappings, in the dependency. Builders must be pure.
///
/// Put the memo inside a variant to cache its content independently per group.
pub fn memo<'a, M, K: Eq + Send + Sync + 'static>(
    dependency: K,
    build: impl FnOnce() -> WorldView<'a, M> + 'a,
) -> WorldView<'a, M> {
    node(Body::Memo(ScopeKey(Arc::new(dependency)), Box::new(build)))
}

#[derive(Clone)]
pub(super) struct Cached {
    scope: Arc<Scope>,
    dependency: ScopeKey,
    theme: Theme,
    depth: usize,
    range: std::ops::Range<usize>,
}

impl<M> ResolvedTree<M> {
    pub(super) fn retain_panels(&mut self, old: &crate::Session, next: &crate::Session) {
        self.memos.retain(|_, entries| {
            entries.retain(|entry| {
                let from = self.panels.partition_point(|&i| i < entry.range.start);
                self.panels[from..]
                    .iter()
                    .take_while(|&&i| i < entry.range.end)
                    .all(|&i| {
                        let node = &self.nodes[i].1;
                        node.panel_namespace().is_none_or(|id| {
                            let a = old.panel(id).unwrap_or(old);
                            let b = next.panel(id).unwrap_or(next);
                            std::ptr::eq(a, b) || a.same_local_view(b)
                        })
                    })
            });
            !entries.is_empty()
        });
    }
}

impl<M> ResolveContext<'_, M> {
    // A single history per observer. Only a child with no further scope splits
    // can be replayed to all members of this equivalent appearance batch.
    pub(super) fn replay(
        &mut self,
        vs: &[Viewer],
        trees: &mut Batch<M>,
        path: &BranchPath,
        dependency: &ScopeKey,
        frame: (Transform3, Motion),
    ) -> bool {
        let Some(history) = self.history else {
            return false;
        };
        let Some((old, cache)) = vs.iter().find_map(|v| {
            trees.get(v)?;
            let tree = &history.get(v)?.tree;
            let cache = tree.memos.get(&path.site)?.iter().find(|c| {
                c.depth == path.depth
                    && c.scope == path.scope
                    && c.dependency == *dependency
                    && std::ptr::eq(&*c.theme, &**self.theme)
            })?;
            Some((tree, cache))
        }) else {
            return false;
        };

        let start = cache.range.start;
        let from = old.panels.partition_point(|&i| i < start);
        for &i in old.panels[from..]
            .iter()
            .take_while(|&&i| i < cache.range.end)
        {
            if let Some(panel) = &old.nodes[i].1.panel_identity {
                self.panels.seen.insert(panel.id.clone());
            }
        }
        if let Some(plan) = self.plan.as_mut() {
            let mut stack = Vec::new();
            for i in cache.range.clone() {
                let (parent, n) = &old.nodes[i];
                while stack.last() != parent.as_ref() && !stack.is_empty() {
                    stack.pop();
                }
                let child = BranchPath {
                    depth: path.depth + 1 + stack.len(),
                    scope: Arc::clone(&path.scope),
                    site: Site::default(),
                };
                plan.record(
                    &child,
                    vs,
                    &n.props,
                    n.local,
                    if i == start { frame } else { old.frames[i] },
                );
                stack.push(i);
            }
        }
        for v in vs {
            let Some(tree) = trees.get_mut(v) else {
                continue;
            };
            let base = tree.nodes.len();
            for i in cache.range.clone() {
                let (parent, n) = &old.nodes[i];
                // Parent indices are relative to the wrapper immediately before the child.
                let rebased = parent.map(|index| (base - 1) + (index - (start - 1)));
                tree.append(rebased, n, if i == start { frame } else { old.frames[i] });
                tree.ends[base + i - start] = base + (old.ends[i] - start);
            }
            tree.ends[base - 1] = tree.nodes.len();
            let mut copy = cache.clone();
            copy.range = base..tree.nodes.len();
            tree.memos.entry(path.site.clone()).or_default().push(copy);
        }
        true
    }

    pub(super) fn remember(
        &self,
        vs: &[Viewer],
        trees: &mut Batch<M>,
        path: &BranchPath,
        dependency: &ScopeKey,
    ) {
        for v in vs {
            let Some(tree) = trees.get_mut(v) else {
                continue;
            };
            let range = tree.path[path.depth] + 1..tree.nodes.len();
            if !range.is_empty() {
                tree.memos
                    .entry(path.site.clone())
                    .or_default()
                    .push(Cached {
                        scope: Arc::clone(&path.scope),
                        dependency: dependency.clone(),
                        theme: self.theme.clone(),
                        depth: path.depth,
                        range,
                    });
            }
        }
    }
}
