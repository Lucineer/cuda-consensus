/*!
# cuda-consensus

Consensus and agreement protocols.

Multiple agents need to agree. Whether it's majority vote on a decision,
Byzantine agreement when some agents are faulty, or quorum-based
consistency, this crate handles the "do we all agree?" problem.

- Majority voting with confidence weighting
- Weighted consensus (expertise-based)
- Quorum management
- Byzantine fault tolerance (simple 3f+1 model)
- Raft-like leader election
- Proposal lifecycle
*/

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A proposal to vote on
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub topic: String,
    pub proposer: String,
    pub options: Vec<ProposalOption>,
    pub created: u64,
    pub deadline_ms: Option<u64>,
    pub status: ProposalStatus,
    pub votes: HashMap<String, Vote>,
    pub required_majority: f64,  // 0-1, default 0.5
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProposalOption {
    pub id: String,
    pub label: String,
    pub votes: u32,
    pub weight: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProposalStatus { Open, Closed, Accepted, Rejected, Expired }

/// A vote
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Vote {
    pub voter: String,
    pub option_id: String,
    pub weight: f64,
    pub confidence: f64,
    pub timestamp: u64,
}

/// Consensus result
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsensusResult {
    pub proposal_id: String,
    pub winner: Option<String>,    // option id
    pub agreement: f64,            // 0-1
    pub participation: f64,        // fraction that voted
    pub quorum_met: bool,
    pub status: ProposalStatus,
}

/// Agent state for Raft-like election
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentRole { Follower, Candidate, Leader }

/// A term in Raft-like election
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Term {
    pub number: u32,
    pub leader: Option<String>,
    pub votes_for: HashMap<String, bool>,
}

/// The consensus system
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsensusSystem {
    pub proposals: HashMap<String, Proposal>,
    pub results: Vec<ConsensusResult>,
    pub agents: HashMap<String, f64>, // agent_id → weight
    pub current_term: u32,
    pub leader: Option<String>,
    pub agent_roles: HashMap<String, AgentRole>,
    pub total_proposals: u64,
    pub total_accepted: u64,
}

impl ConsensusSystem {
    pub fn new() -> Self { ConsensusSystem { proposals: HashMap::new(), results: vec![], agents: HashMap::new(), current_term: 0, leader: None, agent_roles: HashMap::new(), total_proposals: 0, total_accepted: 0 } }

    /// Register an agent with weight
    pub fn register_agent(&mut self, id: &str, weight: f64) {
        self.agents.insert(id.to_string(), weight);
        self.agent_roles.insert(id.to_string(), AgentRole::Follower);
    }

    /// Create a proposal
    pub fn propose(&mut self, topic: &str, proposer: &str, options: &[&str]) -> String {
        let id = format!("prop_{}", self.total_proposals + 1);
        let opts: Vec<ProposalOption> = options.iter().enumerate().map(|(i, label)| {
            ProposalOption { id: format!("opt_{}", i), label: label.to_string(), votes: 0, weight: 0.0 }
        }).collect();
        let proposal = Proposal { id: id.clone(), topic: topic.to_string(), proposer: proposer.to_string(), options: opts, created: now(), deadline_ms: None, status: ProposalStatus::Open, votes: HashMap::new(), required_majority: 0.5 };
        self.proposals.insert(id.clone(), proposal);
        self.total_proposals += 1;
        id
    }

    /// Cast a vote
    pub fn vote(&mut self, proposal_id: &str, voter: &str, option_id: &str, confidence: f64) -> bool {
        let weight = self.agents.get(voter).copied().unwrap_or(1.0);
        if let Some(proposal) = self.proposals.get_mut(proposal_id) {
            if proposal.status != ProposalStatus::Open { return false; }
            if proposal.votes.contains_key(voter) { return false; }
            proposal.votes.insert(voter.to_string(), Vote { voter: voter.to_string(), option_id: option_id.to_string(), weight, confidence, timestamp: now() });
            if let Some(opt) = proposal.options.iter_mut().find(|o| o.id == option_id) { opt.votes += 1; opt.weight += weight * confidence; }
            return true;
        }
        false
    }

    /// Close a proposal and compute result
    pub fn close(&mut self, proposal_id: &str) -> Option<ConsensusResult> {
        let proposal = self.proposals.get(proposal_id)?;
        proposal.status = ProposalStatus::Closed;
        let participation = proposal.votes.len() as f64 / self.agents.len().max(1) as f64;
        let quorum_met = participation >= 0.5; // simple majority quorum

        let mut best_opt = None;
        let mut best_weight = 0.0;
        let mut total_weight = 0.0;
        for opt in &proposal.options {
            total_weight += opt.weight;
            if opt.weight > best_weight { best_weight = opt.weight; best_opt = Some(opt.id.clone()); }
        }
        let agreement = if total_weight > 0.0 { best_weight / total_weight } else { 0.0 };
        let accepted = quorum_met && agreement >= proposal.required_majority;
        let status = if accepted { ProposalStatus::Accepted } else { ProposalStatus::Rejected };

        if let Some(p) = self.proposals.get_mut(proposal_id) { p.status = status; }
        if accepted { self.total_accepted += 1; }

        let result = ConsensusResult { proposal_id: proposal_id.to_string(), winner: best_opt, agreement, participation, quorum_met, status };
        self.results.push(result.clone());
        Some(result)
    }

    /// Byzantine fault tolerance: minimum agents needed
    pub fn byzantine_min_agents(faulty: u32) -> u32 { 3 * faulty + 1 }

    /// Byzantine quorum: minimum for correct decision
    pub fn byzantine_quorum(total: u32, faulty: u32) -> u32 { total - faulty }

    /// Raft-like leader election
    pub fn elect_leader(&mut self) -> Option<String> {
        self.current_term += 1;
        let mut candidates: HashMap<String, u32> = HashMap::new();
        for (agent_id, weight) in &self.agents {
            *candidates.entry(agent_id.clone()).or_insert(0) += *weight as u32;
        }
        let winner = candidates.into_iter().max_by_key(|(_, votes)| *votes).map(|(id, _)| id);
        if let Some(ref leader) = winner {
            self.leader = Some(leader.clone());
            for (id, role) in self.agent_roles.iter_mut() { *role = if id == leader { AgentRole::Leader } else { AgentRole::Follower }; }
        }
        winner
    }

    /// Weighted agreement score between two agents
    pub fn agreement_score(agent_a: &str, agent_b: &str, votes_a: &str, votes_b: &str) -> f64 {
        if votes_a == votes_b { return 1.0; }
        let a_chars: Vec<char> = votes_a.chars().collect();
        let b_chars: Vec<char> = votes_b.chars().collect();
        let agree = a_chars.iter().zip(b_chars.iter()).filter(|(a, b)| a == b).count();
        agree as f64 / a_chars.len().max(b_chars.len()).max(1) as f64
    }

    /// Summary
    pub fn summary(&self) -> String {
        format!("Consensus: {} agents, {} proposals ({} accepted), term={}, leader={:?}",
            self.agents.len(), self.total_proposals, self.total_accepted, self.current_term, self.leader)
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_propose_and_vote() {
        let mut cs = ConsensusSystem::new();
        cs.register_agent("a1", 1.0);
        cs.register_agent("a2", 1.0);
        cs.register_agent("a3", 1.0);
        let pid = cs.propose("destination", "a1", &["left", "right"]);
        cs.vote(&pid, "a1", "opt_0", 0.9);
        cs.vote(&pid, "a2", "opt_0", 0.8);
        cs.vote(&pid, "a3", "opt_1", 0.7);
        let result = cs.close(&pid).unwrap();
        assert_eq!(result.winner, Some("opt_0".into()));
        assert!(result.accepted);
    }

    #[test]
    fn test_no_quorum() {
        let mut cs = ConsensusSystem::new();
        cs.register_agent("a1", 1.0);
        cs.register_agent("a2", 1.0);
        cs.register_agent("a3", 1.0);
        cs.register_agent("a4", 1.0);
        let pid = cs.propose("topic", "a1", &["yes", "no"]);
        cs.vote(&pid, "a1", "opt_0", 0.9);
        // Only 1 of 4 voted = 25% < 50% quorum
        let result = cs.close(&pid).unwrap();
        assert!(!result.quorum_met);
    }

    #[test]
    fn test_double_vote_rejected() {
        let mut cs = ConsensusSystem::new();
        cs.register_agent("a1", 1.0);
        let pid = cs.propose("x", "a1", &["a", "b"]);
        assert!(cs.vote(&pid, "a1", "opt_0", 0.9));
        assert!(!cs.vote(&pid, "a1", "opt_1", 0.8)); // can't vote twice
    }

    #[test]
    fn test_weighted_voting() {
        let mut cs = ConsensusSystem::new();
        cs.register_agent("expert", 5.0);
        cs.register_agent("novice", 1.0);
        let pid = cs.propose("x", "expert", &["safe", "risky"]);
        cs.vote(&pid, "expert", "opt_0", 0.95);
        cs.vote(&pid, "novice", "opt_1", 0.5);
        let result = cs.close(&pid).unwrap();
        assert_eq!(result.winner, Some("opt_0".into())); // expert weight wins
    }

    #[test]
    fn test_byzantine_tolerance() {
        assert_eq!(ConsensusSystem::byzantine_min_agents(1), 4);
        assert_eq!(ConsensusSystem::byzantine_min_agents(2), 7);
    }

    #[test]
    fn test_byzantine_quorum() {
        assert_eq!(ConsensusSystem::byzantine_quorum(4, 1), 3);
    }

    #[test]
    fn test_leader_election() {
        let mut cs = ConsensusSystem::new();
        cs.register_agent("a", 1.0);
        cs.register_agent("b", 5.0);
        cs.register_agent("c", 3.0);
        let leader = cs.elect_leader().unwrap();
        assert_eq!(leader, "b"); // highest weight
        assert_eq!(cs.agent_roles["b"], AgentRole::Leader);
    }

    #[test]
    fn test_agreement_score() {
        let s1 = ConsensusSystem::agreement_score("a", "b", "yes", "yes");
        assert!((s1 - 1.0).abs() < 0.01);
        let s2 = ConsensusSystem::agreement_score("a", "b", "yes", "no");
        assert!((s2 - 0.0).abs() < 0.01);
    }

    #[test]
    fn test_closed_proposal_rejects_votes() {
        let mut cs = ConsensusSystem::new();
        cs.register_agent("a1", 1.0);
        let pid = cs.propose("x", "a1", &["a"]);
        cs.close(&pid);
        assert!(!cs.vote(&pid, "a1", "opt_0", 0.9));
    }

    #[test]
    fn test_summary() {
        let cs = ConsensusSystem::new();
        let s = cs.summary();
        assert!(s.contains("0 agents"));
    }
}
