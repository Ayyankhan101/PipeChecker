"""Graph convolutional network in plain numpy, with hand-derived backprop.

Layer l:   S_l = P_l H_l          P_l = A_hat (propagate) or I (no message passing)
           Z_l = S_l W_l + b_l
           H_{l+1} = relu(Z_l)    (identity on the last layer -> logits)
Loss:      L = 1/N * sum_i sum_r -( p_r y log s(z) + (1-y) log(1-s(z)) )
Backward:  dZ_L = 1/N * ( s(z) (p y + 1 - y) - p y )
           dW_l = S_l^T dZ_l        db_l = sum_i dZ_l
           dH_l = P_l^T (dZ_l W_l^T)
           dZ_{l-1} = dH_l * 1[Z_{l-1} > 0]
`prop=(False, False)` is a plain MLP, `(True, True)` a 2-hop GCN. A_hat is
symmetric, so P^T = P.
"""
import numpy as np
import scipy.sparse as sp


def sigmoid(z):
    return 0.5 * (1.0 + np.tanh(0.5 * z))  # overflow-safe


class GCN:
    def __init__(self, dims, prop, seed=0, dtype=np.float32):
        assert len(prop) == len(dims) - 1
        self.prop, self.dtype = list(prop), dtype
        rng = np.random.default_rng(seed)
        self.params = {}
        for l, (a, b) in enumerate(zip(dims[:-1], dims[1:])):
            self.params[f"W{l}"] = (rng.standard_normal((a, b)) * np.sqrt(2.0 / a)).astype(dtype)
            self.params[f"b{l}"] = np.zeros(b, dtype=dtype)

    def forward(self, X, A):
        cache = []
        H = X
        n_layers = len(self.prop)
        for l in range(n_layers):
            S = A @ H if self.prop[l] else H
            Z = S @ self.params[f"W{l}"] + self.params[f"b{l}"]
            cache.append((S, Z))
            H = np.maximum(Z, 0) if l < n_layers - 1 else Z
        return Z, cache

    def loss_and_grads(self, X, A, Y, pos_w, l2=0.0):
        logits, cache = self.forward(X, A)
        N = X.shape[0]
        s = sigmoid(logits)
        eps = 1e-12
        loss = -np.sum(pos_w * Y * np.log(s + eps) + (1 - Y) * np.log(1 - s + eps)) / N
        loss += 0.5 * l2 * sum(np.sum(w * w) for k, w in self.params.items() if k[0] == "W")
        dZ = (s * (pos_w * Y + 1 - Y) - pos_w * Y) / N
        grads = {}
        for l in reversed(range(len(self.prop))):
            S, Z = cache[l]
            W = self.params[f"W{l}"]
            dW = S.T @ dZ
            grads[f"W{l}"] = np.asarray(dW) + l2 * W
            grads[f"b{l}"] = dZ.sum(0)
            if l > 0:
                dS = dZ @ W.T
                dH = A @ dS if self.prop[l] else dS
                dZ = dH * (cache[l - 1][1] > 0)
        return loss, grads

    def predict_proba(self, X, A):
        return sigmoid(self.forward(X, A)[0])


def neighbor_mean(A_hat):
    """Row-normalised adjacency without self loops (isolated nodes get a zero row)."""
    M = (A_hat - sp.diags(A_hat.diagonal())).tocsr()
    M.eliminate_zeros()
    d = np.asarray(M.sum(1)).ravel()
    return (sp.diags(np.where(d > 0, 1.0 / np.maximum(d, 1e-12), 0.0)) @ M).tocsr().astype(A_hat.dtype)


class SAGE(GCN):
    """GraphSAGE-style layers with separate self and neighbour weights.

    Z_l = H_l Ws_l + (M H_l) Wn_l + b_l,  M = neighbor_mean(A_hat) (not symmetric).
    With Wn = 0 this is exactly the MLP, so message passing can never be forced on
    the network, unlike the GCN layer where self and neighbours share one weight.
    Backward: dH = dZ Ws^T + M^T (dZ Wn^T).
    """

    def __init__(self, dims, hops, seed=0, dtype=np.float32):
        self.prop, self.dtype = [True] * len(hops), dtype  # hops[l] False => Wn_l unused
        self.hops = list(hops)
        rng = np.random.default_rng(seed)
        self.params = {}
        for l, (a, b) in enumerate(zip(dims[:-1], dims[1:])):
            s = np.sqrt(2.0 / a)
            self.params[f"Ws{l}"] = (rng.standard_normal((a, b)) * s).astype(dtype)
            self.params[f"Wn{l}"] = (rng.standard_normal((a, b)) * s * (1.0 if hops[l] else 0.0)).astype(dtype)
            self.params[f"b{l}"] = np.zeros(b, dtype=dtype)

    def forward(self, X, M):
        cache, H = [], X
        for l in range(len(self.hops)):
            N_ = M @ H if self.hops[l] else None
            Z = H @ self.params[f"Ws{l}"] + self.params[f"b{l}"]
            if self.hops[l]:
                Z = Z + N_ @ self.params[f"Wn{l}"]
            cache.append((H, N_, Z))
            H = np.maximum(Z, 0) if l < len(self.hops) - 1 else Z
        return Z, cache

    def loss_and_grads(self, X, M, Y, pos_w, l2=0.0):
        logits, cache = self.forward(X, M)
        N = X.shape[0]
        s = sigmoid(logits)
        eps = 1e-12
        loss = -np.sum(pos_w * Y * np.log(s + eps) + (1 - Y) * np.log(1 - s + eps)) / N
        loss += 0.5 * l2 * sum(np.sum(w * w) for k, w in self.params.items() if k[0] == "W")
        dZ = (s * (pos_w * Y + 1 - Y) - pos_w * Y) / N
        grads = {}
        for l in reversed(range(len(self.hops))):
            H, N_, _ = cache[l]
            Ws, Wn = self.params[f"Ws{l}"], self.params[f"Wn{l}"]
            grads[f"Ws{l}"] = np.asarray(H.T @ dZ) + l2 * Ws
            grads[f"b{l}"] = dZ.sum(0)
            if self.hops[l]:
                grads[f"Wn{l}"] = np.asarray(N_.T @ dZ) + l2 * Wn
            else:
                grads[f"Wn{l}"] = np.zeros_like(Wn)
            if l > 0:
                dH = dZ @ Ws.T
                if self.hops[l]:
                    dH = dH + M.T @ (dZ @ Wn.T)
                dZ = dH * (cache[l - 1][2] > 0)
        return loss, grads


class Adam:
    def __init__(self, params, lr=1e-2, b1=0.9, b2=0.999, eps=1e-8):
        self.lr, self.b1, self.b2, self.eps, self.t = lr, b1, b2, eps, 0
        self.m = {k: np.zeros_like(v) for k, v in params.items()}
        self.v = {k: np.zeros_like(v) for k, v in params.items()}

    def step(self, params, grads):
        self.t += 1
        for k in params:
            self.m[k] = self.b1 * self.m[k] + (1 - self.b1) * grads[k]
            self.v[k] = self.b2 * self.v[k] + (1 - self.b2) * grads[k] ** 2
            mh = self.m[k] / (1 - self.b1 ** self.t)
            vh = self.v[k] / (1 - self.b2 ** self.t)
            params[k] -= (self.lr * mh / (np.sqrt(vh) + self.eps)).astype(params[k].dtype)
