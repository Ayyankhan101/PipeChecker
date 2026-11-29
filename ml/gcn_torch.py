"""PyTorch twin of gcn_numpy.GCN, used to validate the from-scratch implementation.

Starts from the same initial weights and uses the same loss and Adam settings, so
the two loss curves should coincide up to float32 round-off.
"""
import numpy as np
import torch


def to_torch_sparse(m, dtype=torch.float32):
    m = m.tocoo()
    idx = torch.tensor(np.vstack([m.row, m.col]), dtype=torch.long)
    return torch.sparse_coo_tensor(idx, torch.tensor(m.data, dtype=dtype), m.shape).coalesce()


def train_torch(init_params, prop, X, A, Y, pos_w, epochs, lr, l2, optimizer="adam"):
    n_layers = len(prop)
    dt = torch.float64 if next(iter(init_params.values())).dtype == np.float64 else torch.float32
    P = {k: torch.tensor(v.copy(), requires_grad=True) for k, v in init_params.items()}
    Xt, At = to_torch_sparse(X, dt), to_torch_sparse(A, dt)
    Yt, pw = torch.tensor(Y), torch.tensor(pos_w, dtype=dt)
    opt = (torch.optim.Adam if optimizer == "adam" else torch.optim.SGD)(P.values(), lr=lr)
    N = X.shape[0]
    history = []
    for _ in range(epochs):
        opt.zero_grad()
        H = Xt
        for l in range(n_layers):
            S = torch.sparse.mm(At, H) if prop[l] else H
            Z = (torch.sparse.mm(S, P[f"W{l}"]) if S.is_sparse else S @ P[f"W{l}"]) + P[f"b{l}"]
            H = torch.relu(Z) if l < n_layers - 1 else Z
        s = torch.sigmoid(Z)
        loss = -(pw * Yt * torch.log(s + 1e-12) + (1 - Yt) * torch.log(1 - s + 1e-12)).sum() / N
        loss = loss + 0.5 * l2 * sum((P[f"W{l}"] ** 2).sum() for l in range(n_layers))
        history.append(loss.item())
        loss.backward()
        opt.step()
    return history
