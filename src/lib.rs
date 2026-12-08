#![no_std]
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contractmeta, contracttype, symbol_short,
    token, Address, Env, Symbol,
};

contractmeta!(
    key = "source",
    val = "https://github.com/SorobanAgents/soroban-swarm-allowance"
);
contractmeta!(key = "author", val = "SparkyPunk <sparkysolutions10@gmail.com>");

/// Maximum delegation hierarchy depth to bound gas deterministically on Soroban.
pub const MAX_DELEGATION_DEPTH: u32 = 8;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NodeAlreadyExists = 1,
    NodeNotFound = 2,
    Unauthorized = 3,
    InvalidAmount = 4,
    InvalidExpiry = 5,
    CapExceeded = 6,
    NodeFrozen = 7,
    AncestorFrozenOrExpired = 8,
    MaxDepthExceeded = 9,
    NodeExpired = 10,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentNode {
    pub agent: Address,
    pub root_owner: Address,
    pub parent: Option<Address>,
    pub token: Address,
    pub max_stroops: i128,
    pub spent_stroops: i128,
    pub delegated_stroops: i128,
    pub valid_until: u64,
    pub depth: u32,
    pub frozen: bool,
}

#[contracttype]
pub enum DataKey {
    Node(Address),      // keyed by agent Address
    NodeEpoch(Address), // monotonic epoch counter per agent Address
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubtreeUnfrozen {
    #[topic]
    pub caller: Address,
    #[topic]
    pub target_agent: Address,
    pub epoch: u64,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EpochReset {
    #[topic]
    pub caller: Address,
    #[topic]
    pub target_agent: Address,
    pub new_epoch: u64,
}

const SWARM_EVENT: Symbol = symbol_short!("swarm");

#[contract]
pub struct SwarmAllowanceContract;

impl SwarmAllowanceContract {
    fn remaining_capacity(node: &AgentNode) -> Result<i128, Error> {
        let used = node
            .spent_stroops
            .checked_add(node.delegated_stroops)
            .ok_or(Error::CapExceeded)?;
        Ok(node.max_stroops - used)
    }

    /// Walks up the ancestor chain (up to MAX_DELEGATION_DEPTH) to ensure no parent node
    /// has been frozen or expired.
    fn assert_ancestors_active(env: &Env, start_parent: Option<Address>, now: u64) -> Result<(), Error> {
        let mut current = start_parent;
        let mut hops: u32 = 0;

        while let Some(parent_addr) = current {
            if hops >= MAX_DELEGATION_DEPTH {
                return Err(Error::MaxDepthExceeded);
            }
            let parent_node: AgentNode = env
                .storage()
                .persistent()
                .get(&DataKey::Node(parent_addr))
                .ok_or(Error::NodeNotFound)?;

            if parent_node.frozen || now > parent_node.valid_until {
                return Err(Error::AncestorFrozenOrExpired);
            }
            current = parent_node.parent;
            hops += 1;
        }
        Ok(())
    }

    /// Verifies `caller` is the `root_owner` or an ancestor of `target`.
    fn assert_owner_or_ancestor(env: &Env, caller: &Address, target: &AgentNode) -> Result<(), Error> {
        if *caller == target.root_owner {
            return Ok(());
        }
        let mut current = target.parent.clone();
        let mut hops: u32 = 0;
        while let Some(parent_addr) = current {
            if hops >= MAX_DELEGATION_DEPTH {
                break;
            }
            if parent_addr == *caller {
                return Ok(());
            }
            let p: AgentNode = env
                .storage()
                .persistent()
                .get(&DataKey::Node(parent_addr))
                .ok_or(Error::NodeNotFound)?;
            current = p.parent;
            hops += 1;
        }
        Err(Error::Unauthorized)
    }
}

#[contractimpl]
impl SwarmAllowanceContract {
    /// Initialize a Tier-0 root AI agent vault backed by an owner's SEP-41 SAC approval.
    pub fn create_root_vault(
        env: Env,
        owner: Address,
        root_agent: Address,
        token: Address,
        max_stroops: i128,
        valid_until: u64,
    ) -> Result<(), Error> {
        owner.require_auth();

        if max_stroops <= 0 {
            return Err(Error::InvalidAmount);
        }
        if valid_until <= env.ledger().timestamp() {
            return Err(Error::InvalidExpiry);
        }

        let key = DataKey::Node(root_agent.clone());
        if env.storage().persistent().has(&key) {
            return Err(Error::NodeAlreadyExists);
        }

        let root_node = AgentNode {
            agent: root_agent.clone(),
            root_owner: owner.clone(),
            parent: None,
            token,
            max_stroops,
            spent_stroops: 0,
            delegated_stroops: 0,
            valid_until,
            depth: 0,
            frozen: false,
        };

        env.storage().persistent().set(&key, &root_node);
        env.events().publish(
            (SWARM_EVENT, symbol_short!("root")),
            (owner, root_agent, max_stroops),
        );
        Ok(())
    }

    /// Sub-delegate a strictly bounded slice of a parent agent's remaining budget to a child agent
    /// without requiring additional human signatures.
    pub fn delegate_sub_agent(
        env: Env,
        parent_agent: Address,
        child_agent: Address,
        sub_max_stroops: i128,
        requested_valid_until: u64,
    ) -> Result<(), Error> {
        parent_agent.require_auth();

        if sub_max_stroops <= 0 {
            return Err(Error::InvalidAmount);
        }

        let child_key = DataKey::Node(child_agent.clone());
        if env.storage().persistent().has(&child_key) {
            return Err(Error::NodeAlreadyExists);
        }

        let parent_key = DataKey::Node(parent_agent.clone());
        let mut parent: AgentNode = env
            .storage()
            .persistent()
            .get(&parent_key)
            .ok_or(Error::NodeNotFound)?;

        let now = env.ledger().timestamp();
        if parent.frozen {
            return Err(Error::NodeFrozen);
        }
        if now > parent.valid_until {
            return Err(Error::NodeExpired);
        }
        Self::assert_ancestors_active(&env, parent.parent.clone(), now)?;

        if parent.depth + 1 >= MAX_DELEGATION_DEPTH {
            return Err(Error::MaxDepthExceeded);
        }

        let remaining = Self::remaining_capacity(&parent)?;
        if sub_max_stroops > remaining {
            return Err(Error::CapExceeded);
        }

        // Clamp child deadline so sub-agents can never outlive their parent.
        let effective_expiry = if requested_valid_until < parent.valid_until {
            requested_valid_until
        } else {
            parent.valid_until
        };
        if effective_expiry <= now {
            return Err(Error::InvalidExpiry);
        }

        // Reserve sub-allowance on parent before writing child node.
        parent.delegated_stroops = parent
            .delegated_stroops
            .checked_add(sub_max_stroops)
            .ok_or(Error::CapExceeded)?;
        env.storage().persistent().set(&parent_key, &parent);

        let child_node = AgentNode {
            agent: child_agent.clone(),
            root_owner: parent.root_owner.clone(),
            parent: Some(parent_agent.clone()),
            token: parent.token.clone(),
            max_stroops: sub_max_stroops,
            spent_stroops: 0,
            delegated_stroops: 0,
            valid_until: effective_expiry,
            depth: parent.depth + 1,
            frozen: false,
        };
        env.storage().persistent().set(&child_key, &child_node);

        env.events().publish(
            (SWARM_EVENT, symbol_short!("delegate")),
            (parent_agent, child_agent, sub_max_stroops),
        );
        Ok(())
    }

    /// Execute a real SEP-41 SAC `transfer_from` spend on behalf of `agent`, verifying both
    /// the node's own remaining capacity and the entire ancestor chain.
    pub fn spend_delegated(
        env: Env,
        agent: Address,
        destination: Address,
        amount: i128,
    ) -> Result<(), Error> {
        agent.require_auth();

        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }

        let key = DataKey::Node(agent.clone());
        let mut node: AgentNode = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::NodeNotFound)?;

        let now = env.ledger().timestamp();
        if node.frozen {
            return Err(Error::NodeFrozen);
        }
        if now > node.valid_until {
            return Err(Error::NodeExpired);
        }
        Self::assert_ancestors_active(&env, node.parent.clone(), now)?;

        let remaining = Self::remaining_capacity(&node)?;
        if amount > remaining {
            return Err(Error::CapExceeded);
        }

        // Checks-Effects-Interactions: deduct spent balance prior to external SAC transfer.
        node.spent_stroops = node
            .spent_stroops
            .checked_add(amount)
            .ok_or(Error::CapExceeded)?;
        env.storage().persistent().set(&key, &node);

        let token_client = token::Client::new(&env, &node.token);
        let spender = env.current_contract_address();
        token_client.transfer_from(&spender, &node.root_owner, &destination, &amount);

        env.events()
            .publish((SWARM_EVENT, symbol_short!("spend")), (agent, destination, amount));
        Ok(())
    }

    /// Freeze a target agent node (and transitively halt all of its descendants in 1 tx).
    /// Callable by `root_owner` or any ancestor of `target_agent`.
    pub fn freeze_subtree(env: Env, caller: Address, target_agent: Address) -> Result<(), Error> {
        caller.require_auth();

        let key = DataKey::Node(target_agent.clone());
        let mut node: AgentNode = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::NodeNotFound)?;

        Self::assert_owner_or_ancestor(&env, &caller, &node)?;

        node.frozen = true;
        env.storage().persistent().set(&key, &node);

        env.events()
            .publish((SWARM_EVENT, symbol_short!("freeze")), (caller, target_agent));
        Ok(())
    }

    /// Unfreeze a previously frozen agent subtree and increment its recovery epoch counter.
    /// Callable strictly by `root_owner` or an ancestor of `target_agent` (unrelated sibling branches are rejected).
    pub fn unfreeze_subtree(
        env: Env,
        caller: Address,
        target_agent: Address,
    ) -> Result<u64, Error> {
        caller.require_auth();

        let key = DataKey::Node(target_agent.clone());
        let mut node: AgentNode = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::NodeNotFound)?;

        Self::assert_owner_or_ancestor(&env, &caller, &node)?;

        node.frozen = false;
        env.storage().persistent().set(&key, &node);

        let epoch_key = DataKey::NodeEpoch(target_agent.clone());
        let next_epoch = env
            .storage()
            .persistent()
            .get::<DataKey, u64>(&epoch_key)
            .unwrap_or(0)
            .saturating_add(1);
        env.storage().persistent().set(&epoch_key, &next_epoch);

        SubtreeUnfrozen {
            caller,
            target_agent,
            epoch: next_epoch,
        }
        .publish(&env);
        Ok(next_epoch)
    }

    /// Reset a target agent's spent counter for a new allowance epoch and increment its epoch counter.
    /// Callable strictly by `root_owner` or an ancestor of `target_agent`.
    pub fn reset_epoch(env: Env, caller: Address, target_agent: Address) -> Result<u64, Error> {
        caller.require_auth();

        let key = DataKey::Node(target_agent.clone());
        let mut node: AgentNode = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::NodeNotFound)?;

        Self::assert_owner_or_ancestor(&env, &caller, &node)?;

        node.spent_stroops = 0;
        env.storage().persistent().set(&key, &node);

        let epoch_key = DataKey::NodeEpoch(target_agent.clone());
        let new_epoch = env
            .storage()
            .persistent()
            .get::<DataKey, u64>(&epoch_key)
            .unwrap_or(0)
            .saturating_add(1);
        env.storage().persistent().set(&epoch_key, &new_epoch);

        EpochReset {
            caller,
            target_agent,
            new_epoch,
        }
        .publish(&env);
        Ok(new_epoch)
    }

    /// Fetch the current recovery/reset epoch counter for an agent node.
    pub fn get_node_epoch(env: Env, agent: Address) -> u64 {
        env.storage()
            .persistent()
            .get(&DataKey::NodeEpoch(agent))
            .unwrap_or(0)
    }

    /// Fetch node allocation, spent/delegated state, depth, and freeze flag.
    pub fn get_node(env: Env, agent: Address) -> Option<AgentNode> {
        env.storage().persistent().get(&DataKey::Node(agent))
    }
}

#[cfg(test)]
mod test;
