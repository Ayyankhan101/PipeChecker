//! Gradient-boosted tree ensemble evaluator: plain Rust, no dependencies.
//!
//! Trees are trained offline (`ml/secrets/export_forest.py`) and stored as flat arrays, node 0 being the root. A
//! sample goes left when `x[f] <= t`; a leaf is marked by `f == -1`. The raw score is the sum of the leaf values
//! reached, a logit. `v` holds the leaf output for leaves and, for internal nodes, the value the tree would give if
//! it stopped there; that is what `contributions` uses to say which inputs moved the score (Saabas path
//! attribution: each split gets the change in value from the node above to the node below).

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Tree {
    f: Vec<i32>,
    t: Vec<f32>,
    l: Vec<i32>,
    r: Vec<i32>,
    v: Vec<f32>,
}

impl Tree {
    /// Check that every index points inside the arrays, so scoring can never panic on a bad file.
    fn is_valid(&self, n_features: usize) -> bool {
        let n = self.f.len();
        n > 0
            && [self.t.len(), self.l.len(), self.r.len(), self.v.len()]
                .iter()
                .all(|&len| len == n)
            && (0..n).all(|i| {
                if self.f[i] < 0 {
                    return true;
                }
                let in_range = |c: i32| c > i as i32 && (c as usize) < n;
                (self.f[i] as usize) < n_features && in_range(self.l[i]) && in_range(self.r[i])
            })
    }

    /// Walk from the root to a leaf, calling `step(feature, value change)` at every split. Returns the leaf value.
    fn walk(&self, x: &dyn Fn(usize) -> f32, mut step: impl FnMut(usize, f32)) -> f32 {
        let mut n = 0usize;
        while self.f[n] >= 0 {
            let f = self.f[n] as usize;
            let next = if x(f) <= self.t[n] {
                self.l[n]
            } else {
                self.r[n]
            } as usize;
            step(f, self.v[next] - self.v[n]);
            n = next;
        }
        self.v[n]
    }
}

pub struct Forest {
    trees: Vec<Tree>,
}

impl Forest {
    /// `None` when any tree has an index that points outside its arrays.
    pub fn new(trees: Vec<Tree>, n_features: usize) -> Option<Forest> {
        trees
            .iter()
            .all(|t| t.is_valid(n_features))
            .then_some(Forest { trees })
    }

    /// Raw score (a logit) for the inputs `x(i)`.
    pub fn z(&self, x: &dyn Fn(usize) -> f32) -> f32 {
        self.trees.iter().map(|t| t.walk(x, |_, _| {})).sum()
    }

    /// The forest's starting score and, per input, how much it added on top: `z == bias + sum(contributions)`.
    pub fn contributions(&self, x: &dyn Fn(usize) -> f32) -> (f32, BTreeMap<usize, f32>) {
        let mut by_feature = BTreeMap::new();
        let mut bias = 0.0;
        for t in &self.trees {
            bias += t.v[0];
            t.walk(x, |f, d| *by_feature.entry(f).or_insert(0.0) += d);
        }
        (bias, by_feature)
    }

    pub fn len(&self) -> usize {
        self.trees.len()
    }

    pub fn is_empty(&self) -> bool {
        self.trees.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two stumps: feature 0 splits at 0.5 (values -1 / +1, root 0), feature 1 splits at 2.0 (values -0.5 / 0.5).
    fn forest() -> Forest {
        let json = r#"[
            {"f":[0,-1,-1],"t":[0.5,0,0],"l":[1,-1,-1],"r":[2,-1,-1],"v":[0.0,-1.0,1.0]},
            {"f":[1,-1,-1],"t":[2.0,0,0],"l":[1,-1,-1],"r":[2,-1,-1],"v":[0.1,-0.5,0.5]}
        ]"#;
        Forest::new(serde_json::from_str(json).unwrap(), 2).unwrap()
    }

    #[test]
    fn sums_the_leaves_reached() {
        let x = |i: usize| [0.9, 1.0][i];
        assert!((forest().z(&x) - 0.5).abs() < 1e-6); // 1.0 + (-0.5)
        let x = |i: usize| [0.1, 3.0][i];
        assert!((forest().z(&x) - (-0.5)).abs() < 1e-6); // -1.0 + 0.5
    }

    #[test]
    fn contributions_add_up_to_the_score() {
        let f = forest();
        let x = |i: usize| [0.9, 1.0][i];
        let (bias, by) = f.contributions(&x);
        assert!((bias + by.values().sum::<f32>() - f.z(&x)).abs() < 1e-6);
        assert!((by[&0] - 1.0).abs() < 1e-6 && (by[&1] - (-0.6)).abs() < 1e-6);
    }

    #[test]
    fn rejects_indices_that_point_outside_the_tree() {
        let bad: Vec<Tree> = serde_json::from_str(
            r#"[{"f":[0,-1],"t":[0.5,0],"l":[1,-1],"r":[7,-1],"v":[0.0,1.0]}]"#,
        )
        .unwrap();
        assert!(Forest::new(bad, 2).is_none());
        let cycle: Vec<Tree> = serde_json::from_str(
            r#"[{"f":[0,-1],"t":[0.5,0],"l":[0,-1],"r":[1,-1],"v":[0.0,1.0]}]"#,
        )
        .unwrap();
        assert!(Forest::new(cycle, 2).is_none());
    }
}
