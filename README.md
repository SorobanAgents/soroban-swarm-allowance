# soroban-swarm-allowance

**Hierarchical Multi-Agent Sub-Allowance Delegation Tree Vault on Stellar Soroban (Protocol 30)**

While standard AI smart accounts limit budgets only at a flat `(owner, agent)` level, autonomous swarms frequently delegate subtasks to secondary worker agents. `soroban-swarm-allowance` implements an **on-chain recursive delegation tree** up to depth 8:

- **Parent-to-Child Budget Partitioning (`delegate_sub_agent`):** A parent agent reserves a strict slice of its remaining allowance (`spent + delegated <= max_stroops`) for a child agent with **zero extra human signatures**.
- **Bounded Deadlines:** Child expiries are automatically clamped (`min(requested, parent.valid_until)`) so descendants can never outlive ancestors.
- **1-Tx Cascading Subtree Kill-Switch (`freeze_subtree`):** Owners or ancestors can freeze any branch node; every `spend_delegated` checks its ancestor chain before calling SEP-41 SAC `transfer_from`.
- **Real On-Chain Token Movement:** Executes real `soroban_sdk::token::Client::transfer_from` movements backed by the owner's SAC approval.

## Live Stellar Testnet Verification

| Item | Proof / Link |
| :--- | :--- |
| **Testnet Contract ID** | [`CACOOQDXYS5KW42CEPV4UAYGGBXCJW5RX5UOJ7THDDFV5GIHJR2M56DW`](https://stellar.expert/explorer/testnet/contract/CACOOQDXYS5KW42CEPV4UAYGGBXCJW5RX5UOJ7THDDFV5GIHJR2M56DW) |
| **Settlement Token (Native XLM SAC)** | `CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC` |
| **Create Root Vault Tx** | [`87ee3bf5...`](https://stellar.expert/explorer/testnet/tx/87ee3bf5993800ced589fdcc3b08fc1f93b253350eeead1954b75047a2c19760) |
| **Delegate Child Sub-Agent Tx** | [`96f10b17...`](https://stellar.expert/explorer/testnet/tx/96f10b171b24b14cd5a24cb83119e319674c951c551398ae86ba809725e6a7e8) |
| **Child SAC Spend Tx** | [`1907be48...`](https://stellar.expert/explorer/testnet/tx/1907be4849286220fac1dbb8e9a7f71b08f36d880021fc2d604725530c211275) |
| **Subtree Freeze Tx** | [`728cf181...`](https://stellar.expert/explorer/testnet/tx/728cf1815bda4e5bc3f463d9871faf3cd47017a4ffd0a6da4fba26da7371f10a) (`Error(Contract, #7)` enforced post-freeze) |

## Quickstart & Tests

```bash
cargo test
cargo build --target wasm32v1-none --release
```

5/5 Soroban Rust unit & invariant tests passing (`soroban-sdk v27.0.2`).

## Community & Support

- **Discord (`Sparky SorobanAgents`):** [https://discord.gg/NJKWyQ97AV](https://discord.gg/NJKWyQ97AV) (`#swarm-allowance`, `#wave-issues`, `#dev-help`)

## License

MIT — SparkyPunk (`SorobanAgents`)
