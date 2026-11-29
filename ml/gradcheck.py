"""Finite-difference check of the hand-written backprop in gcn_numpy.py.

Compares analytic gradients with central differences (L(w+h) - L(w-h)) / 2h in
float64 on a random graph, for the MLP and for 1- and 2-hop GCNs.
"""
import numpy as np
import scipy.sparse as sp
from gcn_numpy import GCN, SAGE, neighbor_mean


def random_graph(n=12, d=8, r=3, seed=1):
    rng = np.random.default_rng(seed)
    X = sp.csr_matrix(rng.random((n, d)) * (rng.random((n, d)) < 0.5))
    A = sp.random(n, n, density=0.25, random_state=seed, format="csr")
    A = ((A + A.T) > 0).astype(float) + sp.eye(n)
    A.data[:] = 1.0
    deg = np.asarray(A.sum(1)).ravel() ** -0.5
    A_hat = (sp.diags(deg) @ A @ sp.diags(deg)).tocsr()
    Y = (rng.random((n, r)) < 0.4).astype(float)
    return X, A_hat, Y


def check(prop, h=1e-6, l2=0.01, sage=False):
    X, A, Y = random_graph()
    pos_w = np.array([1.0, 3.0, 5.0])
    if sage:
        A = neighbor_mean(A)
        net = SAGE([X.shape[1], 6, 3], prop, seed=3, dtype=np.float64)
    else:
        net = GCN([X.shape[1], 6, 3], prop, seed=3, dtype=np.float64)
    _, grads = net.loss_and_grads(X, A, Y, pos_w, l2)
    worst = 0.0
    for name, w in net.params.items():
        flat = w.reshape(-1)
        for i in range(flat.size):
            old = flat[i]
            flat[i] = old + h
            lp, _ = net.loss_and_grads(X, A, Y, pos_w, l2)
            flat[i] = old - h
            lm, _ = net.loss_and_grads(X, A, Y, pos_w, l2)
            flat[i] = old
            num = (lp - lm) / (2 * h)
            ana = grads[name].reshape(-1)[i]
            worst = max(worst, abs(num - ana) / max(1e-8, abs(num) + abs(ana)))
    return worst


if __name__ == "__main__":
    for sage in (False, True):
        for prop in [(False, False), (True, False), (True, True)]:
            err = check(prop, sage=sage)
            name = "SAGE" if sage else "GCN "
            print(f"{name} prop={prop}: max relative error {err:.2e} {'OK' if err < 1e-5 else 'FAIL'}")
