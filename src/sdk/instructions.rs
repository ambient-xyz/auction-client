//! Builders for newer V2 and SmallV3 programs; the target program must support the
//! chosen format. Generic policy helpers emit newer V2 payloads (617/193 bytes),
//! while SmallV3 program revision `4f7756b` expects 585/161 bytes. The Small settings
//! helpers retain that shorter format. New auctions use V4, including Small.
//! Existing SmallV3 builders remain available for deployed-format tooling.

use crate::ID as program_id;
use ambient_auction_api::state::{
    ConfigPolicyV2, ConfigPolicyV2Flags, RequestTier, RequestTierConfigV2,
};
use ambient_auction_api::{
    BundleVerificationDisputeV2Kind, FluxPagePricing, PUBKEY_BYTES, REQUEST_BUNDLE_SEED,
    instruction::*,
};
use solana_sdk::{
    incinerator,
    instruction::{AccountMeta, Instruction},
    pubkey::{MAX_SEED_LEN, Pubkey},
};
use solana_system_interface::program as system_program;
use solana_vote_interface::program as vote;
use std::net::IpAddr;
use std::num::NonZeroU64;

use super::init_config_plan;
use super::{
    BundleDisputeRound, find_auction, find_bundle_dispute_verifier_page_v2, find_bundle_registry,
    find_bundle_verifier_page_v2, find_child_bundle, find_config_policy_v2, init_bundle_plan,
    miner_flux_balance_address, open_bundle_escrow_v4_plan, open_priced_bundle_escrow_v4_plan,
    open_small_bundle_escrow_v4_plan, place_bid_plan, request_job_plan, reveal_bid_plan,
    submit_job_plan,
};

#[allow(clippy::too_many_arguments)]
fn build_post_bundle_result_v2_instruction(
    target_program_id: Pubkey,
    authority: Pubkey,
    bundle_escrow: Pubkey,
    bundle_verifier_page: Option<Pubkey>,
    result_hash: [u8; 32],
    posted_output_tokens: u64,
    page_index: u16,
    page_entries: &[ambient_auction_api::BundleVerifierPageV2Entry],
    input_tokens: Option<[u64; ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES]>,
) -> Instruction {
    assert!(
        page_entries.len() <= ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES,
        "page entries exceed BundleVerifierPageV2 capacity"
    );

    let padded_page_entries = {
        let mut entries = [ambient_auction_api::BundleVerifierPageV2Entry::default();
            ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES];
        for (index, entry) in page_entries.iter().copied().enumerate() {
            entries[index] = entry;
        }
        entries
    };

    let bundle_verifier_page_meta = bundle_verifier_page.map(|page| AccountMeta::new(page, false));
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = PostBundleResultV2Accounts {
        authority: &AccountMeta::new(authority, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        config_policy: &AccountMeta::new(config_policy, false),
        bundle_verifier_page: bundle_verifier_page_meta.as_ref(),
        bundle_verification_dispute: None,
    };

    let post = PostBundleResultV2Args {
        result_hash,
        posted_output_tokens,
        page_index,
        page_entry_count: page_entries.len() as u16,
        _reserved: [0; 4],
        page_entries: padded_page_entries,
    };
    let data = match input_tokens {
        None => post.to_bytes(),
        Some(input_tokens) => PostBundleResultV3Args { post, input_tokens }.to_bytes(),
    };

    Instruction {
        program_id: target_program_id,
        data,
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

fn build_post_bundle_pricing_instruction(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    page_index: u16,
    pricing_entries: &[ambient_auction_api::BundleJobPricingV4],
    flux: Option<FluxPagePricing>,
) -> Instruction {
    assert!(
        !pricing_entries.is_empty(),
        "pricing page must contain at least one entry"
    );
    assert!(
        pricing_entries.len() <= ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES,
        "pricing entries exceed BundleVerifierPageV2 capacity"
    );
    assert!(
        page_index < u16::from(ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGES),
        "pricing page index exceeds bundle page capacity"
    );

    let mut padded_pricing_entries = [ambient_auction_api::BundleJobPricingV4::default();
        ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES];
    padded_pricing_entries[..pricing_entries.len()].copy_from_slice(pricing_entries);

    let bundle_verifier_page =
        find_bundle_verifier_page_v2(target_program_id, bundle_escrow, page_index);
    let account_metas = PostBundlePricingAccounts {
        coordinator: &AccountMeta::new_readonly(coordinator, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        bundle_verifier_page: &AccountMeta::new(bundle_verifier_page, false),
    };

    let pricing = PostBundlePricingArgs {
        page_index,
        pricing_entry_count: pricing_entries.len() as u8,
        _reserved: [0; 5],
        pricing_entries: padded_pricing_entries,
    };
    Instruction {
        program_id: target_program_id,
        data: match flux {
            Some(flux) => PostFluxBundlePricingArgs { pricing, flux }.to_bytes(),
            None => pricing.to_bytes(),
        },
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn append_data(
    payer: Pubkey,
    account_data: &[u8],
    // will be truncated if longer than 32
    seed: &str,
    offset: u64,
    data_account_key: Pubkey,
    // None if compression is not used
    decompressed_data_length: Option<NonZeroU64>,
) -> Instruction {
    let seed_len = seed.len().min(MAX_SEED_LEN);

    debug_assert!(
        seed.len() <= MAX_SEED_LEN,
        "Seed too long; truncated to 32 bytes"
    );

    let mut padded_seed = [0u8; MAX_SEED_LEN];
    padded_seed[..seed_len].copy_from_slice(&seed.as_bytes()[..seed_len]);

    let mut data = AppendDataArgs {
        offset,
        seed: padded_seed,
        seed_len: seed_len as u64,
        decompressed_data_length,
    }
    .to_bytes();

    data.extend_from_slice(account_data);

    let accounts_infos = AppendDataAccounts {
        data_authority: &AccountMeta::new(payer, true),
        data_account: &AccountMeta::new(data_account_key, false),
        system_program: &AccountMeta::new_readonly(solana_system_interface::program::ID, false),
    };

    Instruction {
        program_id,
        accounts: accounts_infos.iter_owned().collect::<Vec<_>>(),
        data,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn request_job(
    authority: Pubkey,
    input_hash: [u8; PUBKEY_BYTES],
    input_hash_iv: Option<[u8; 16]>,
    job_request_seed: [u8; MAX_SEED_LEN],
    input_tokens: u64,
    max_output_tokens: u64,
    new_bundle_lamports: u64,
    new_auction_lamports: u64,
    bundle_key: Pubkey,
    max_price_per_output_token: u64,
    context_length_tier: RequestTier,
    expiry_duration_tier: RequestTier,
    input_data_account: Option<Pubkey>,
    // TODO: this should be used not hardcoded
    _additional_bundles: Option<u64>,
) -> Instruction {
    request_job_plan(
        authority,
        input_hash,
        input_hash_iv,
        job_request_seed,
        input_tokens,
        max_output_tokens,
        new_bundle_lamports,
        new_auction_lamports,
        bundle_key,
        max_price_per_output_token,
        context_length_tier,
        expiry_duration_tier,
        input_data_account,
        _additional_bundles,
    )
    .0
}

pub fn place_bid(
    authority: Pubkey,
    auction: Pubkey,
    price_per_output_token: u64,
    // seed used to hash bid price
    // later used to reveal the price
    price_hash_seed: [u8; 32],
    endpoint: (IpAddr, u16),
    node_encryption_publickey: Option<[u8; 32]>,
) -> Instruction {
    place_bid_plan(
        authority,
        auction,
        price_per_output_token,
        price_hash_seed,
        endpoint,
        node_encryption_publickey,
    )
    .0
}

pub fn reveal_bid(
    bidder_key: Pubkey,
    auction_key: Pubkey,
    bundle_key: Pubkey,
    vote_account: Pubkey,
    vote_authority: Pubkey,
    args: RevealBidArgs,
) -> Instruction {
    reveal_bid_plan(
        bidder_key,
        auction_key,
        bundle_key,
        vote_account,
        vote_authority,
        args,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub fn submit_job(
    authority: Pubkey,
    bundle_key: Pubkey,
    job_request_key: Pubkey,
    data: SubmitJobOutputArgs,
    // account to be used as the job output account.
    // this is required if an input data account is used for the request
    output_data_account: Option<Pubkey>,
) -> Instruction {
    submit_job_plan(
        authority,
        bundle_key,
        job_request_key,
        data,
        output_data_account,
    )
    .0
}

pub fn end_auction(signer: Pubkey, bundle_key: Pubkey, vote_account: Pubkey) -> Instruction {
    let auction_key = find_auction(bundle_key);

    let account_metas = EndAuctionAccounts {
        auction: &AccountMeta::new(auction_key, false),
        bundle: &AccountMeta::new(bundle_key, false),
        vote_account: &AccountMeta::new(vote_account, false),
        payer: &AccountMeta::new(signer, true),
    };

    Instruction {
        program_id,
        data: EndAuctionArgs {}.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn cancel_bundle(
    signer: Pubkey,
    // the parent of the bundle to be cancelled
    parent_bundle_key: Pubkey,
    bundle_key: Pubkey,
    bundle_bump: u8,
    context_length_tier: RequestTier,
    expiry_duration_tier: RequestTier,
    bundle_lamports: u64,
) -> Instruction {
    let registry = find_bundle_registry(context_length_tier, expiry_duration_tier);
    let child_bundle = find_child_bundle(bundle_key);
    let child_bundle_bump =
        Pubkey::find_program_address(&[REQUEST_BUNDLE_SEED, bundle_key.as_ref()], &program_id).1;

    let account_metas = CancelBundleAccounts {
        payer: &AccountMeta::new(signer, true),
        bundle: &AccountMeta::new(bundle_key, false),
        child_bundle: &AccountMeta::new(child_bundle, false),
        registry: &AccountMeta::new(registry, false),
        system_program: &AccountMeta::new_readonly(solana_system_interface::program::ID, false),
    };

    Instruction {
        program_id,
        data: CancelBundleArgs {
            parent_bundle_key: parent_bundle_key.to_bytes().into(),
            bundle_bump: bundle_bump.into(),
            context_length_tier,
            expiry_duration_tier,
            child_bundle_bump: child_bundle_bump as u64,
            bundle_lamports,
        }
        .to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn close_bid(
    bid_authority: Pubkey,
    auction_payer: Pubkey,
    bid_key: Pubkey,
    auction_key: Pubkey,
    bundle_key: Pubkey,
    vote_account: Pubkey,
    vote_authority: Pubkey,
) -> Instruction {
    let account_metas = CloseBidAccounts {
        bid_authority: &AccountMeta::new(bid_authority, true),
        bid: &AccountMeta::new_readonly(bid_key, false),
        auction_payer: &AccountMeta::new(auction_payer, true),
        auction: &AccountMeta::new(auction_key, false),
        bundle: &AccountMeta::new_readonly(bundle_key, false),
        vote_account: &AccountMeta::new(vote_account, false),
        vote_authority: &AccountMeta::new(vote_authority, true),
        vote_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(vote::ID.to_bytes()),
            false,
        ),
    };

    Instruction {
        program_id,
        data: CloseBidArgs {}.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub struct CloseRequest {
    pub request_authority: Pubkey,
    pub job_request_key: Pubkey,
    pub bundle_payer: Pubkey,
    pub bundle_key: Pubkey,
    pub auction_key: Pubkey,
    pub auction_payer: Pubkey,
    pub context_length_tier: RequestTier,
    pub expiry_duration_tier: RequestTier,
    pub new_bundle_lamports: u64,
    pub new_auction_lamports: u64,
}

pub fn close_request(args: CloseRequest) -> Instruction {
    let CloseRequest {
        request_authority,
        job_request_key,
        bundle_payer,
        bundle_key,
        auction_key,
        auction_payer,
        context_length_tier,
        expiry_duration_tier,
        new_bundle_lamports,
        new_auction_lamports,
    } = args;

    let registry = find_bundle_registry(context_length_tier, expiry_duration_tier);
    let child_bundle_key = find_child_bundle(bundle_key);
    let new_bundle_bump =
        Pubkey::find_program_address(&[REQUEST_BUNDLE_SEED, bundle_key.as_ref()], &program_id).1;
    let child_auction_key = find_auction(child_bundle_key);

    let account_metas = CloseRequestAccounts {
        request_authority: &AccountMeta::new(request_authority, true),
        job_request: &AccountMeta::new(job_request_key, false),
        bundle_payer: &AccountMeta::new(bundle_payer, false),
        bundle: &AccountMeta::new(bundle_key, false),
        registry: &AccountMeta::new(registry, false),
        auction: &AccountMeta::new(auction_key, false),
        auction_payer: &AccountMeta::new(auction_payer, false),
        child_bundle: &AccountMeta::new(child_bundle_key, false),
        child_auction: &AccountMeta::new(child_auction_key, false),
        // pay from the request authority
        child_bundle_payer: &AccountMeta::new(request_authority, true),
    };

    Instruction {
        program_id,
        data: CloseRequestArgs {
            new_bundle_lamports,
            new_auction_lamports,
            new_bundle_bump: new_bundle_bump as u64,
        }
        .to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn submit_validation(
    bundle_key: Pubkey,
    vote_account: Pubkey,
    vote_authority: Pubkey,
    job_request_key: Pubkey,
    data: SubmitValidationArgs,
) -> Instruction {
    let account_metas = SubmitValidationAccounts {
        bundle: &AccountMeta::new(bundle_key, false),
        vote_account: &AccountMeta::new(vote_account, false),
        vote_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(vote::ID.to_bytes()),
            false,
        ),
        vote_authority: &AccountMeta::new(vote_authority, true),
        job_request: &AccountMeta::new(job_request_key, false),
    };

    Instruction {
        program_id,
        data: data.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn init_bundle(
    payer: Pubkey,
    context_length_tier: RequestTier,
    expiry_duration_tier: RequestTier,
    // lamports used to initialize the bundle account
    bundle_lamports: u64,
    // lamports used to initialize the bundle registry account
    registry_lamports: u64,
) -> Instruction {
    init_bundle_plan(
        payer,
        context_length_tier,
        expiry_duration_tier,
        bundle_lamports,
        registry_lamports,
    )
    .0
}

pub fn init_config(payer: Pubkey, args: InitConfigArgs) -> Instruction {
    init_config_plan(payer, args).0
}

pub fn init_config_policy_v2(
    target_program_id: Pubkey,
    payer: Pubkey,
    config_policy_lamports: u64,
    initial_admin_authority: Pubkey,
    service_authority: Pubkey,
    policy: ConfigPolicyV2,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);

    let account_metas = InitConfigPolicyV2Accounts {
        authority: &AccountMeta::new(payer, true),
        config_policy: &AccountMeta::new(config_policy, false),
        system_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(system_program::ID.to_bytes()),
            false,
        ),
    };

    Instruction {
        program_id: target_program_id,
        data: InitConfigPolicyV2Args {
            config_policy_lamports,
            initial_admin_authority: initial_admin_authority.to_bytes().into(),
            service_authority: service_authority.to_bytes().into(),
            policy_flags: policy.policy_flags,
            minimum_bundle_auction_pairs: policy.minimum_bundle_auction_pairs,
            max_auction_credits_per_update: policy.max_auction_credits_per_update,
            v2_verifiers_per_auction: policy.v2_verifiers_per_auction,
            v2_verifier_quorum: policy.v2_verifier_quorum,
            _reserved0: [0; 6],
            missed_verification_dispute_window_slots: policy
                .missed_verification_dispute_window_slots,
            dispute_verification_window_slots: policy.dispute_verification_window_slots,
            paid_verification_dispute_window_slots: policy.paid_verification_dispute_window_slots,
            paid_verification_dispute_bond_lamports: policy.paid_verification_dispute_bond_lamports,
            tier_configs: policy.tier_configs,
        }
        .to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

fn empty_set_config_policy_v2_args(patch_kind: ConfigPolicyV2PatchKind) -> SetConfigPolicyV2Args {
    SetConfigPolicyV2Args {
        patch_kind,
        authority_kind: ConfigPolicyV2AuthorityKind::ADMIN,
        authority_index: 0,
        v2_verifiers_per_auction: 0,
        v2_verifier_quorum: 0,
        _reserved0: [0; 3],
        tier: 0,
        policy_flags: ConfigPolicyV2Flags::empty(),
        max_auction_credits_per_update: 0,
        missed_verification_dispute_window_slots: 0,
        dispute_verification_window_slots: 0,
        paid_verification_dispute_window_slots: 0,
        paid_verification_dispute_bond_lamports: 0,
        authority: [0; 32].into(),
        tier_config: RequestTierConfigV2 {
            bid_reveal_duration: 0,
            active_auction_duration: 0,
            bundle_duration: 0,
            requests_per_bundle: 0,
            max_context_length_tokens: 0,
            job_submission_duration_slots: 0,
            bid_commitment_amount_multiplier: 0,
            auction_credits_multiplier: 0,
            settlement_window_slots: 0,
            result_window_slots: 0,
            verification_window_slots: 0,
            claim_window_slots: 0,
        },
    }
}

fn set_config_policy_v2_with_args(
    target_program_id: Pubkey,
    authority: Pubkey,
    args: impl InstructionBytes,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);

    let account_metas = SetConfigPolicyV2Accounts {
        authority: &AccountMeta::new(authority, true),
        config_policy: &AccountMeta::new(config_policy, false),
    };

    Instruction {
        program_id: target_program_id,
        data: args.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn set_config_policy_v2_flags(
    target_program_id: Pubkey,
    authority: Pubkey,
    policy_flags: ConfigPolicyV2Flags,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyV2Args {
            policy_flags,
            ..empty_set_config_policy_v2_args(ConfigPolicyV2PatchKind::FLAGS)
        },
    )
}

pub fn set_config_policy_v2_admin_authority(
    target_program_id: Pubkey,
    authority: Pubkey,
    authority_index: u8,
    admin_authority: Pubkey,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyV2Args {
            authority_kind: ConfigPolicyV2AuthorityKind::ADMIN,
            authority_index,
            authority: admin_authority.to_bytes().into(),
            ..empty_set_config_policy_v2_args(ConfigPolicyV2PatchKind::AUTHORITY)
        },
    )
}

pub fn set_config_policy_v2_service_authority(
    target_program_id: Pubkey,
    authority: Pubkey,
    authority_index: u8,
    service_authority: Pubkey,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyV2Args {
            authority_kind: ConfigPolicyV2AuthorityKind::SERVICE,
            authority_index,
            authority: service_authority.to_bytes().into(),
            ..empty_set_config_policy_v2_args(ConfigPolicyV2PatchKind::AUTHORITY)
        },
    )
}

pub fn set_config_policy_v2_verifier_settings(
    target_program_id: Pubkey,
    authority: Pubkey,
    v2_verifiers_per_auction: u8,
    v2_verifier_quorum: u8,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyV2Args {
            v2_verifiers_per_auction,
            v2_verifier_quorum,
            ..empty_set_config_policy_v2_args(ConfigPolicyV2PatchKind::VERIFIER_SETTINGS)
        },
    )
}

pub fn set_config_policy_v2_tier_config(
    target_program_id: Pubkey,
    authority: Pubkey,
    tier: RequestTier,
    tier_config: RequestTierConfigV2,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyV2Args {
            tier: u64::from(tier),
            tier_config,
            ..empty_set_config_policy_v2_args(ConfigPolicyV2PatchKind::TIER_CONFIG)
        },
    )
}

pub fn set_config_policy_v2_max_auction_credits_per_update(
    target_program_id: Pubkey,
    authority: Pubkey,
    max_auction_credits_per_update: u64,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyV2Args {
            max_auction_credits_per_update,
            ..empty_set_config_policy_v2_args(
                ConfigPolicyV2PatchKind::MAX_AUCTION_CREDITS_PER_UPDATE,
            )
        },
    )
}

pub fn set_config_policy_v2_dispute_settings(
    target_program_id: Pubkey,
    authority: Pubkey,
    missed_verification_dispute_window_slots: u64,
    dispute_verification_window_slots: u64,
    paid_verification_dispute_window_slots: u64,
    paid_verification_dispute_bond_lamports: u64,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyV2Args {
            missed_verification_dispute_window_slots,
            dispute_verification_window_slots,
            paid_verification_dispute_window_slots,
            paid_verification_dispute_bond_lamports,
            ..empty_set_config_policy_v2_args(ConfigPolicyV2PatchKind::DISPUTE_SETTINGS)
        },
    )
}

fn empty_set_config_policy_small_v3_args(
    patch_kind: ConfigPolicyV2PatchKind,
) -> SetConfigPolicySmallV3Args {
    let empty = empty_set_config_policy_v2_args(patch_kind);
    SetConfigPolicySmallV3Args {
        patch_kind,
        authority_kind: empty.authority_kind,
        authority_index: 0,
        v2_verifiers_per_auction: 0,
        v2_verifier_quorum: 0,
        small_credit_enabled: 0,
        _reserved0: [0; 2],
        tier: 0,
        policy_flags: ConfigPolicyV2Flags::empty(),
        max_auction_credits_per_update: 0,
        authority: [0; 32].into(),
        tier_config: empty.tier_config,
    }
}

pub fn set_config_policy_v2_small_credit_settings(
    target_program_id: Pubkey,
    authority: Pubkey,
    enabled: bool,
    mint: Pubkey,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicySmallV3Args {
            small_credit_enabled: u8::from(enabled),
            authority: mint.to_bytes().into(),
            ..empty_set_config_policy_small_v3_args(ConfigPolicyV2PatchKind::SMALL_CREDIT_SETTINGS)
        },
    )
}

/// Replace the exact-replay policy (patch kind 8). `ReplayPolicyV1::default()` turns exact replay off.
pub fn set_config_policy_v2_replay_settings(
    target_program_id: Pubkey,
    authority: Pubkey,
    replay: ambient_auction_api::ReplayPolicyV1,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicyReplayV1Args {
            patch_kind: ConfigPolicyV2PatchKind::REPLAY_SETTINGS,
            _reserved0: [0; 7],
            replay,
        },
    )
}

/// Anchor the SHA-256 of an engine's span commit (exact replay). `engine` is SHA-256 of the engine id; the miner's
/// node key signs, and `payer` funds the anchor account on the first anchor.
pub fn anchor_replay_spans_v1(
    target_program_id: Pubkey,
    miner_node: Pubkey,
    payer: Pubkey,
    engine: [u8; 32],
    span_id: u64,
    commit_sha256: [u8; 32],
) -> Instruction {
    let replay_anchor = super::find_replay_anchor_v1(target_program_id, miner_node, engine);
    let account_metas = AnchorReplaySpansV1Accounts {
        miner_node: &AccountMeta::new_readonly(miner_node, true),
        payer: &AccountMeta::new(payer, true),
        replay_anchor: &AccountMeta::new(replay_anchor, false),
        system_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(system_program::ID.to_bytes()),
            false,
        ),
    };

    Instruction {
        program_id: target_program_id,
        data: AnchorReplaySpansV1Args {
            engine,
            span_id,
            commit_sha256,
        }
        .to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn set_config_policy_v2_small_credit_slash_authority(
    target_program_id: Pubkey,
    authority: Pubkey,
    slash_authority: Pubkey,
) -> Instruction {
    set_config_policy_v2_with_args(
        target_program_id,
        authority,
        SetConfigPolicySmallV3Args {
            authority: slash_authority.to_bytes().into(),
            ..empty_set_config_policy_small_v3_args(
                ConfigPolicyV2PatchKind::SMALL_CREDIT_SLASH_AUTHORITY,
            )
        },
    )
}

pub fn slash_small_credits(
    target_program_id: Pubkey,
    slash_authority: Pubkey,
    mint: Pubkey,
    token_account: Pubkey,
    token_program: Pubkey,
    amount: u64,
    sequence: u64,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = SlashSmallCreditsAccounts {
        slash_authority: &AccountMeta::new_readonly(slash_authority, true),
        config_policy: &AccountMeta::new(config_policy, false),
        mint: &AccountMeta::new(mint, false),
        token_account: &AccountMeta::new(token_account, false),
        token_program: &AccountMeta::new_readonly(token_program, false),
    };

    Instruction {
        program_id: target_program_id,
        data: SlashSmallCreditsArgs { amount, sequence }.to_bytes(),
        accounts: account_metas.iter_owned().collect(),
    }
}

pub fn init_bundle_verifier_page_v2(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_escrow: Pubkey,
    page_index: u16,
    bundle_verifier_page_lamports: u64,
) -> Instruction {
    let bundle_verifier_page =
        find_bundle_verifier_page_v2(target_program_id, bundle_escrow, page_index);
    let account_metas = InitBundleVerifierPageV2Accounts {
        payer: &AccountMeta::new(payer, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        bundle_verifier_page: &AccountMeta::new(bundle_verifier_page, false),
        system_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(system_program::ID.to_bytes()),
            false,
        ),
    };

    Instruction {
        program_id: target_program_id,
        data: InitBundleVerifierPageV2Args {
            bundle_verifier_page_lamports,
            page_index,
            _reserved: [0; 6],
        }
        .to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn init_bundle_dispute_verifier_page_v2(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_escrow: Pubkey,
    page_index: u16,
    bundle_verifier_page_lamports: u64,
) -> Instruction {
    let mut instruction = init_bundle_verifier_page_v2(
        target_program_id,
        payer,
        bundle_escrow,
        page_index,
        bundle_verifier_page_lamports,
    );
    instruction.accounts[2].pubkey =
        find_bundle_dispute_verifier_page_v2(target_program_id, bundle_escrow, page_index);
    instruction
}

#[allow(clippy::too_many_arguments)]
pub fn open_bundle_escrow_v4(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_version: u32,
    reward_tier: RequestTier,
    bundle_hash: [u8; 32],
    coordinator: Pubkey,
    requester_refund_recipient: Pubkey,
    total_input_tokens: u64,
    max_output_tokens: u64,
    escrow_lamports: u64,
    expected_page_count: u8,
) -> Instruction {
    open_bundle_escrow_v4_plan(
        target_program_id,
        payer,
        bundle_version,
        reward_tier,
        bundle_hash,
        coordinator,
        requester_refund_recipient,
        total_input_tokens,
        max_output_tokens,
        escrow_lamports,
        expected_page_count,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub fn open_small_bundle_escrow_v4(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_version: u32,
    bundle_hash: [u8; 32],
    coordinator: Pubkey,
    requester_refund_recipient: Pubkey,
    total_input_tokens: u64,
    max_output_tokens: u64,
    expected_page_count: u8,
    winner_node_pubkey: Pubkey,
) -> Instruction {
    open_small_bundle_escrow_v4_plan(
        target_program_id,
        payer,
        bundle_version,
        bundle_hash,
        coordinator,
        requester_refund_recipient,
        total_input_tokens,
        max_output_tokens,
        expected_page_count,
        winner_node_pubkey,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub fn open_priced_bundle_escrow_v4(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_version: u32,
    reward_tier: RequestTier,
    bundle_hash: [u8; 32],
    coordinator: Pubkey,
    requester_refund_recipient: Pubkey,
    total_input_tokens: u64,
    max_output_tokens: u64,
    escrow_lamports: u64,
    expected_page_count: u8,
    pricing_commitment: [u8; 32],
) -> Instruction {
    open_priced_bundle_escrow_v4_plan(
        target_program_id,
        payer,
        bundle_version,
        reward_tier,
        bundle_hash,
        coordinator,
        requester_refund_recipient,
        total_input_tokens,
        max_output_tokens,
        escrow_lamports,
        expected_page_count,
        pricing_commitment,
    )
    .0
}

pub fn commit_small_auction_settlement_v4(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    auction_hash: [u8; 32],
) -> Instruction {
    let account_metas = CommitSmallAuctionSettlementV4Accounts {
        coordinator: &AccountMeta::new_readonly(coordinator, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        config_policy: &AccountMeta::new_readonly(find_config_policy_v2(target_program_id), false),
    };
    Instruction {
        program_id: target_program_id,
        data: CommitSmallAuctionSettlementV4Args { auction_hash }.to_bytes(),
        accounts: account_metas.iter_owned().collect(),
    }
}

pub fn commit_auction_settlement_v2(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    winner_vote_account: Pubkey,
    auction_hash: [u8; 32],
    winner_node_pubkey: Pubkey,
    clearing_price_per_output_token: u64,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = CommitAuctionSettlementV2Accounts {
        coordinator: &AccountMeta::new(coordinator, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        config_policy: &AccountMeta::new(config_policy, false),
        winner_vote_account: &AccountMeta::new(winner_vote_account, false),
    };

    Instruction {
        program_id: target_program_id,
        data: CommitAuctionSettlementV2Args {
            auction_hash,
            winner_node_pubkey: winner_node_pubkey.to_bytes(),
            clearing_price_per_output_token,
        }
        .to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

/// Complete a deployed SmallV3 escrow with immediate verifier selection.
pub fn commit_auction_settlement_small_v3(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    winner_vote_account: Pubkey,
    auction_hash: [u8; 32],
    winner_node_pubkey: Pubkey,
) -> Instruction {
    let mut instruction = commit_auction_settlement_v2(
        target_program_id,
        coordinator,
        bundle_escrow,
        winner_vote_account,
        auction_hash,
        winner_node_pubkey,
        0,
    );
    instruction.accounts.extend([
        AccountMeta::new_readonly(
            Pubkey::new_from_array(ambient_auction_api::AUCTION_VERIFIERS_HISTORY_ID),
            false,
        ),
        AccountMeta::new_readonly(solana_sdk::sysvar::slot_hashes::ID, false),
    ]);
    instruction
}

pub fn commit_auction_settlement_v3(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    winner_vote_account: Pubkey,
    auction_hash: [u8; 32],
    winner_node_pubkey: Pubkey,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = CommitAuctionSettlementV3Accounts {
        coordinator: &AccountMeta::new_readonly(coordinator, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        config_policy: &AccountMeta::new_readonly(config_policy, false),
        winner_vote_account: &AccountMeta::new_readonly(winner_vote_account, false),
    };

    Instruction {
        program_id: target_program_id,
        data: CommitAuctionSettlementV3Args {
            auction_hash,
            winner_node_pubkey: winner_node_pubkey.to_bytes(),
        }
        .to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn post_bundle_result_v2(
    target_program_id: Pubkey,
    authority: Pubkey,
    bundle_escrow: Pubkey,
    bundle_verifier_page: Pubkey,
    result_hash: [u8; 32],
    posted_output_tokens: u64,
    page_index: u16,
    page_entries: &[ambient_auction_api::BundleVerifierPageV2Entry],
) -> Instruction {
    build_post_bundle_result_v2_instruction(
        target_program_id,
        authority,
        bundle_escrow,
        Some(bundle_verifier_page),
        result_hash,
        posted_output_tokens,
        page_index,
        page_entries,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn post_bundle_result_v3(
    target_program_id: Pubkey,
    authority: Pubkey,
    bundle_escrow: Pubkey,
    bundle_verifier_page: Pubkey,
    result_hash: [u8; 32],
    posted_output_tokens: u64,
    page_index: u16,
    page_entries: &[ambient_auction_api::BundleVerifierPageV2Entry],
    input_tokens: &[u64],
) -> Instruction {
    assert_eq!(
        page_entries.len(),
        input_tokens.len(),
        "small page entries and input-token values must match"
    );
    assert!(
        input_tokens.len() <= ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES,
        "input-token values exceed BundleVerifierPageV2 capacity"
    );
    let mut padded_input_tokens = [0; ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES];
    padded_input_tokens[..input_tokens.len()].copy_from_slice(input_tokens);

    build_post_bundle_result_v2_instruction(
        target_program_id,
        authority,
        bundle_escrow,
        Some(bundle_verifier_page),
        result_hash,
        posted_output_tokens,
        page_index,
        page_entries,
        Some(padded_input_tokens),
    )
}

/// Small V4 pages use the same input-token payload as SmallV3.
pub use post_bundle_result_v3 as post_small_bundle_result_v4;

#[allow(clippy::too_many_arguments)]
pub fn post_small_bundle_dispute_result_v4(
    target_program_id: Pubkey,
    submitter: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    bundle_verifier_page: Pubkey,
    result_hash: [u8; 32],
    posted_output_tokens: u64,
    page_index: u16,
    page_entries: &[ambient_auction_api::BundleVerifierPageV2Entry],
    input_tokens: &[u64],
) -> Instruction {
    let (bundle_escrow, dispute) = bundle_escrow.into().addresses(target_program_id);
    let mut instruction = post_small_bundle_result_v4(
        target_program_id,
        submitter,
        bundle_escrow,
        bundle_verifier_page,
        result_hash,
        posted_output_tokens,
        page_index,
        page_entries,
        input_tokens,
    );
    instruction
        .accounts
        .push(AccountMeta::new_readonly(dispute, false));
    instruction
}

pub fn post_bundle_pricing(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    page_index: u16,
    pricing_entries: &[ambient_auction_api::BundleJobPricingV4],
) -> Instruction {
    build_post_bundle_pricing_instruction(
        target_program_id,
        coordinator,
        bundle_escrow,
        page_index,
        pricing_entries,
        None,
    )
}

/// Posts fixed Flux awards and ordinary per-token prices in their original job order.
pub fn post_flux_bundle_pricing(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    page_index: u16,
    pricing_entries: &[ambient_auction_api::BundleJobPricingV4],
    flux: FluxPagePricing,
) -> Instruction {
    build_post_bundle_pricing_instruction(
        target_program_id,
        coordinator,
        bundle_escrow,
        page_index,
        pricing_entries,
        Some(flux),
    )
}

pub fn seal_bundle_pricing(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    bundle_verifier_pages: &[Pubkey],
) -> Instruction {
    assert!(
        !bundle_verifier_pages.is_empty(),
        "bundle pricing must contain at least one verifier page"
    );
    assert!(
        bundle_verifier_pages.len() <= usize::from(ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGES),
        "bundle pricing exceeds verifier page capacity"
    );

    let page_metas = bundle_verifier_pages
        .iter()
        .copied()
        .map(|page| AccountMeta::new_readonly(page, false))
        .collect::<Vec<_>>();
    let account_metas = SealBundlePricingAccounts {
        coordinator: &AccountMeta::new_readonly(coordinator, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        bundle_verifier_pages: &page_metas,
    };

    Instruction {
        program_id: target_program_id,
        data: SealBundlePricingArgs { _reserved: [0; 8] }.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn post_bundle_result_v2_legacy(
    target_program_id: Pubkey,
    authority: Pubkey,
    bundle_escrow: Pubkey,
    result_hash: [u8; 32],
    posted_output_tokens: u64,
) -> Instruction {
    build_post_bundle_result_v2_instruction(
        target_program_id,
        authority,
        bundle_escrow,
        None,
        result_hash,
        posted_output_tokens,
        0,
        &[],
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn finalize_bundle_verification_v2(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    winner_node: Pubkey,
    requester_refund_recipient: Pubkey,
    verification_hash: [u8; 32],
    accepted_output_tokens: u64,
    winner_payout_lamports: u64,
    verdict: VerificationVerdictV2,
    quorum_verifier_bitmap: u8,
    bundle_verifier_pages: &[Pubkey],
) -> Instruction {
    let page_accounts: Vec<_> = bundle_verifier_pages
        .iter()
        .map(|page| AccountMeta::new(*page, false))
        .collect();

    finalize_bundle_verification_v2_with_remaining_accounts(
        target_program_id,
        coordinator,
        bundle_escrow,
        winner_node,
        requester_refund_recipient,
        verification_hash,
        accepted_output_tokens,
        winner_payout_lamports,
        verdict,
        quorum_verifier_bitmap,
        &page_accounts,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn finalize_bundle_verification_v2_with_remaining_accounts(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    winner_node: Pubkey,
    requester_refund_recipient: Pubkey,
    verification_hash: [u8; 32],
    accepted_output_tokens: u64,
    winner_payout_lamports: u64,
    verdict: VerificationVerdictV2,
    quorum_verifier_bitmap: u8,
    remaining_accounts: &[AccountMeta],
) -> Instruction {
    finalize_bundle_verification_v2_with_args(
        target_program_id,
        coordinator,
        bundle_escrow,
        winner_node,
        requester_refund_recipient,
        FinalizeBundleVerificationV2Args {
            verification_hash,
            accepted_output_tokens,
            winner_payout_lamports,
            verdict,
            quorum_verifier_bitmap,
            _reserved: [0; 6],
        },
        remaining_accounts,
    )
}

/// Builds a finalize instruction from the exact arguments covered by the verifier signatures.
pub fn finalize_bundle_verification_v2_with_args(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: Pubkey,
    winner_node: Pubkey,
    requester_refund_recipient: Pubkey,
    args: FinalizeBundleVerificationV2Args,
    remaining_accounts: &[AccountMeta],
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = FinalizeBundleVerificationV2Accounts {
        coordinator: &AccountMeta::new(coordinator, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        winner_node: &AccountMeta::new(winner_node, false),
        requester_refund_recipient: &AccountMeta::new(requester_refund_recipient, false),
        instructions_sysvar: &AccountMeta::new_readonly(
            solana_sdk::sysvar::instructions::ID,
            false,
        ),
        remaining_accounts,
        config_policy: &AccountMeta::new(config_policy, false),
    };

    Instruction {
        program_id: target_program_id,
        data: args.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn finalize_disputed_bundle_verification_v2(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    winner_node: Pubkey,
    requester_refund_recipient: Pubkey,
    bond_refund_recipient: Pubkey,
    verification_hash: [u8; 32],
    accepted_output_tokens: u64,
    winner_payout_lamports: u64,
    verdict: VerificationVerdictV2,
    quorum_verifier_bitmap: u8,
    bundle_verifier_page_pairs: &[(Pubkey, Pubkey)],
) -> Instruction {
    finalize_disputed_bundle_verification_v2_with_args(
        target_program_id,
        coordinator,
        bundle_escrow,
        winner_node,
        requester_refund_recipient,
        bond_refund_recipient,
        FinalizeBundleVerificationV2Args {
            verification_hash,
            accepted_output_tokens,
            winner_payout_lamports,
            verdict,
            quorum_verifier_bitmap,
            _reserved: [0; 6],
        },
        bundle_verifier_page_pairs,
    )
}

/// Finalizes a dispute with the signed payout and the corresponding staging and canonical pages.
#[allow(clippy::too_many_arguments)]
pub fn finalize_disputed_bundle_verification_v2_with_args(
    target_program_id: Pubkey,
    coordinator: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    winner_node: Pubkey,
    requester_refund_recipient: Pubkey,
    bond_refund_recipient: Pubkey,
    args: FinalizeBundleVerificationV2Args,
    bundle_verifier_page_pairs: &[(Pubkey, Pubkey)],
) -> Instruction {
    let (bundle_escrow, bundle_verification_dispute) =
        bundle_escrow.into().addresses(target_program_id);
    let mut trailing_accounts = Vec::with_capacity(3 + bundle_verifier_page_pairs.len() * 2);
    trailing_accounts.push(AccountMeta::new(bundle_verification_dispute, false));
    trailing_accounts.push(AccountMeta::new(bond_refund_recipient, false));
    trailing_accounts.push(AccountMeta::new(incinerator::ID, false));
    for (staging_page, canonical_page) in bundle_verifier_page_pairs {
        trailing_accounts.push(AccountMeta::new_readonly(*staging_page, false));
        trailing_accounts.push(AccountMeta::new(*canonical_page, false));
    }
    finalize_bundle_verification_v2_with_args(
        target_program_id,
        coordinator,
        bundle_escrow,
        winner_node,
        requester_refund_recipient,
        args,
        &trailing_accounts,
    )
}

pub fn dispute_bundle_verification_v2(
    target_program_id: Pubkey,
    dispute_payer: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    bond_refund_recipient: Pubkey,
    kind: BundleVerificationDisputeV2Kind,
) -> Instruction {
    let round = bundle_escrow.into();
    let (bundle_escrow, bundle_verification_dispute) = round.addresses(target_program_id);
    let config_policy = find_config_policy_v2(target_program_id);
    let history = AccountMeta::new_readonly(
        Pubkey::new_from_array(ambient_auction_api::AUCTION_VERIFIERS_HISTORY_ID),
        false,
    );
    let account_metas = DisputeBundleVerificationV2Accounts {
        dispute_payer: &AccountMeta::new(dispute_payer, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        bundle_verification_dispute: &AccountMeta::new(bundle_verification_dispute, false),
        bond_refund_recipient: &AccountMeta::new(bond_refund_recipient, false),
        config_policy: &AccountMeta::new(config_policy, false),
        system_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(system_program::ID.to_bytes()),
            false,
        ),
        auction_verifiers: (kind == BundleVerificationDisputeV2Kind::PaidVerdictDispute)
            .then_some(&history),
    };

    let dispute = DisputeBundleVerificationV2Args {
        kind,
        _reserved: [0; 7],
    };
    let data = match round.round {
        Some(round) => DisputeBundleVerificationV2RoundArgs { dispute, round }.to_bytes(),
        None => dispute.to_bytes(),
    };
    Instruction {
        program_id: target_program_id,
        data,
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

fn select_bundle_verifiers_v2(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    selection_account: Option<Pubkey>,
    bond_refund_recipient: Option<Pubkey>,
) -> Instruction {
    let selection_account = selection_account.map(|key| AccountMeta::new(key, false));
    let bond_refund_recipient = bond_refund_recipient.map(|key| AccountMeta::new(key, false));
    let account_metas = SelectBundleVerifiersV2Accounts {
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        auction_verifiers: &AccountMeta::new_readonly(
            Pubkey::new_from_array(ambient_auction_api::AUCTION_VERIFIERS_HISTORY_ID),
            false,
        ),
        slot_hashes: &AccountMeta::new_readonly(solana_sdk::sysvar::slot_hashes::ID, false),
        selection_account: selection_account.as_ref(),
        bond_refund_recipient: bond_refund_recipient.as_ref(),
    };

    Instruction {
        program_id: target_program_id,
        data: SelectBundleVerifiersV2Args {}.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn select_initial_bundle_verifiers_v2(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
) -> Instruction {
    select_bundle_verifiers_v2(target_program_id, bundle_escrow, None, None)
}

/// Select a full committee or refund the escrow to its stored requester.
pub fn select_initial_with_refund_v2(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    requester_refund_recipient: Pubkey,
) -> Instruction {
    select_bundle_verifiers_v2(
        target_program_id,
        bundle_escrow,
        Some(requester_refund_recipient),
        None,
    )
}

pub fn select_replacement_bundle_verifiers_v2(
    target_program_id: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
) -> Instruction {
    let (bundle_escrow, dispute) = bundle_escrow.into().addresses(target_program_id);
    select_bundle_verifiers_v2(target_program_id, bundle_escrow, Some(dispute), None)
}

/// Select a paid replacement committee or refund the stored bond recipient.
pub fn select_paid_replacement_v2(
    target_program_id: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    bond_refund_recipient: Pubkey,
) -> Instruction {
    let (bundle_escrow, dispute) = bundle_escrow.into().addresses(target_program_id);
    select_bundle_verifiers_v2(
        target_program_id,
        bundle_escrow,
        Some(dispute),
        Some(bond_refund_recipient),
    )
}

/// The winner and mint come from the escrow. The program enforces both values.
pub fn claim_small_credits_v4(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    winner_node: Pubkey,
    mint: Pubkey,
) -> Instruction {
    let token_program = solana_sdk::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
    let token_account = Pubkey::find_program_address(
        &[winner_node.as_ref(), token_program.as_ref(), mint.as_ref()],
        &solana_sdk::pubkey!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"),
    )
    .0;
    let accounts = ClaimSmallCreditsV4Accounts {
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        config_policy: &AccountMeta::new_readonly(find_config_policy_v2(target_program_id), false),
        mint: &AccountMeta::new(mint, false),
        token_account: &AccountMeta::new(token_account, false),
        token_program: &AccountMeta::new_readonly(token_program, false),
    };
    Instruction {
        program_id: target_program_id,
        accounts: accounts.iter_owned().collect(),
        data: ClaimSmallCreditsV4Args {}.to_bytes(),
    }
}

/// Credits the winner using the original account list, which includes the refund wallet.
pub fn claim_flux_earnings(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_escrow: Pubkey,
    miner: Pubkey,
    requester_refund_recipient: Pubkey,
) -> Instruction {
    build_claim_flux_earnings(
        target_program_id,
        payer,
        bundle_escrow,
        miner,
        Some(requester_refund_recipient),
    )
}

/// Credits the escrow's award to its winner's balance. The payer funds the first account creation.
pub fn claim_flux_earnings_to_balance(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_escrow: Pubkey,
    miner: Pubkey,
) -> Instruction {
    build_claim_flux_earnings(target_program_id, payer, bundle_escrow, miner, None)
}

fn build_claim_flux_earnings(
    target_program_id: Pubkey,
    payer: Pubkey,
    bundle_escrow: Pubkey,
    miner: Pubkey,
    requester_refund_recipient: Option<Pubkey>,
) -> Instruction {
    let balance = miner_flux_balance_address(target_program_id, miner);
    let refund = requester_refund_recipient.map(|key| AccountMeta::new(key, false));
    let accounts = ClaimFluxEarningsToBalanceAccounts {
        payer: &AccountMeta::new(payer, true),
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        miner_balance: &AccountMeta::new(balance, false),
        requester_refund_recipient: refund.as_ref(),
        system_program: &AccountMeta::new_readonly(system_program::ID, false),
    };
    Instruction {
        program_id: target_program_id,
        accounts: accounts.iter_owned().collect(),
        data: ClaimFluxEarningsArgs {}.to_bytes(),
    }
}

/// Sends the escrow's available refund to its recorded recipient.
pub fn claim_bundle_refund(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    requester_refund_recipient: Pubkey,
) -> Instruction {
    let accounts = ClaimBundleRefundAccounts {
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        requester_refund_recipient: &AccountMeta::new(requester_refund_recipient, false),
    };
    Instruction {
        program_id: target_program_id,
        accounts: accounts.iter_owned().collect(),
        data: ClaimBundleRefundArgs {}.to_bytes(),
    }
}

/// Pays or burns a decided bond according to the outcome recorded in the dispute.
pub fn claim_dispute_bond(
    target_program_id: Pubkey,
    bundle_verification_dispute: Pubkey,
    bond_refund_recipient: Pubkey,
) -> Instruction {
    build_claim_dispute_bond(
        target_program_id,
        bundle_verification_dispute,
        Some(bond_refund_recipient),
    )
}

/// Burns a forfeited bond. The recorded recipient can collect the account rent later.
pub fn burn_dispute_bond(
    target_program_id: Pubkey,
    bundle_verification_dispute: Pubkey,
) -> Instruction {
    build_claim_dispute_bond(target_program_id, bundle_verification_dispute, None)
}

fn build_claim_dispute_bond(
    target_program_id: Pubkey,
    bundle_verification_dispute: Pubkey,
    bond_refund_recipient: Option<Pubkey>,
) -> Instruction {
    let refund = bond_refund_recipient.map(|key| AccountMeta::new(key, false));
    let accounts = ClaimDisputeBondAccounts {
        bundle_verification_dispute: &AccountMeta::new(bundle_verification_dispute, false),
        bond_refund_recipient: refund.as_ref(),
        incinerator: &AccountMeta::new(incinerator::ID, false),
    };
    Instruction {
        program_id: target_program_id,
        accounts: accounts.iter_owned().collect(),
        data: ClaimDisputeBondArgs {}.to_bytes(),
    }
}

/// Withdraws whole lamports to the signing miner's wallet.
pub fn withdraw_flux_earnings(target_program_id: Pubkey, miner: Pubkey) -> Instruction {
    let balance = miner_flux_balance_address(target_program_id, miner);
    let accounts = WithdrawFluxEarningsAccounts {
        miner: &AccountMeta::new(miner, true),
        miner_balance: &AccountMeta::new(balance, false),
    };
    Instruction {
        program_id: target_program_id,
        accounts: accounts.iter_owned().collect(),
        data: WithdrawFluxEarningsArgs {}.to_bytes(),
    }
}

pub fn claim_winner_lstake_v2(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    winner_vote_account: Pubkey,
    vote_authority: Pubkey,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = ClaimWinnerLstakeV2Accounts {
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        winner_vote_account: &AccountMeta::new(winner_vote_account, false),
        vote_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(vote::ID.to_bytes()),
            false,
        ),
        vote_authority: &AccountMeta::new(vote_authority, true),
        config_policy: &AccountMeta::new(config_policy, false),
    };

    Instruction {
        program_id: target_program_id,
        data: ClaimWinnerLstakeV2Args {}.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn claim_verifier_lstake_v2(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    verifier_vote_account: Pubkey,
    vote_authority: Pubkey,
    bundle_verifier_pages: &[Pubkey],
) -> Instruction {
    let page_accounts: Vec<_> = bundle_verifier_pages
        .iter()
        .map(|page| AccountMeta::new(*page, false))
        .collect();
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = ClaimVerifierLstakeV2Accounts {
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        verifier_vote_account: &AccountMeta::new(verifier_vote_account, false),
        vote_program: &AccountMeta::new_readonly(
            Pubkey::new_from_array(vote::ID.to_bytes()),
            false,
        ),
        vote_authority: &AccountMeta::new(vote_authority, true),
        bundle_verifier_pages: &page_accounts,
        config_policy: &AccountMeta::new(config_policy, false),
    };

    Instruction {
        program_id: target_program_id,
        data: ClaimVerifierLstakeV2Args {}.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn expire_bundle_escrow_v2(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    requester_refund_recipient: Pubkey,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);
    let account_metas = ExpireBundleEscrowV2Accounts {
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        requester_refund_recipient: &AccountMeta::new(requester_refund_recipient, false),
        config_policy: &AccountMeta::new(config_policy, false),
        remaining_accounts: &[],
    };

    Instruction {
        program_id: target_program_id,
        data: ExpireBundleEscrowV2Args {}.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn expire_disputed_bundle_escrow_v2(
    target_program_id: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    requester_refund_recipient: Pubkey,
    bond_refund_recipient: Pubkey,
    winner_node: Option<Pubkey>,
) -> Instruction {
    let config_policy = find_config_policy_v2(target_program_id);
    let (bundle_escrow, bundle_verification_dispute) =
        bundle_escrow.into().addresses(target_program_id);
    let mut remaining_accounts = vec![
        AccountMeta::new(bundle_verification_dispute, false),
        AccountMeta::new(bond_refund_recipient, false),
    ];
    if let Some(winner_node) = winner_node {
        remaining_accounts.push(AccountMeta::new(winner_node, false));
    }
    let account_metas = ExpireBundleEscrowV2Accounts {
        bundle_escrow: &AccountMeta::new(bundle_escrow, false),
        requester_refund_recipient: &AccountMeta::new(requester_refund_recipient, false),
        config_policy: &AccountMeta::new(config_policy, false),
        remaining_accounts: &remaining_accounts,
    };

    Instruction {
        program_id: target_program_id,
        data: ExpireBundleEscrowV2Args {}.to_bytes(),
        accounts: account_metas.iter_owned().collect::<Vec<_>>(),
    }
}

pub fn close_bundle_verifier_page_v4(
    target_program_id: Pubkey,
    bundle_escrow: Pubkey,
    funder: Pubkey,
    page_index: u16,
    disputed: bool,
) -> Instruction {
    let page = if disputed {
        find_bundle_dispute_verifier_page_v2(target_program_id, bundle_escrow, page_index)
    } else {
        find_bundle_verifier_page_v2(target_program_id, bundle_escrow, page_index)
    };
    Instruction {
        program_id: target_program_id,
        accounts: vec![
            AccountMeta::new(funder, false),
            AccountMeta::new(bundle_escrow, false),
            AccountMeta::new(page, false),
        ],
        data: ambient_auction_api::CloseBundleVerifierPageV4Args {
            page_index,
            disputed: u8::from(disputed),
            _reserved: [0; 5],
        }
        .to_bytes(),
    }
}

pub fn authorize_bundle_dispute_evidence_v4(
    target_program_id: Pubkey,
    submitter: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    verification_hash: [u8; 32],
    page_hashes: [[u8; 32]; ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGES as usize],
    quorum_verifier_bitmap: u8,
) -> Instruction {
    let (bundle_escrow, dispute) = bundle_escrow.into().addresses(target_program_id);
    Instruction {
        program_id: target_program_id,
        accounts: vec![
            AccountMeta::new_readonly(submitter, true),
            AccountMeta::new_readonly(bundle_escrow, false),
            AccountMeta::new(dispute, false),
            AccountMeta::new_readonly(solana_sdk::sysvar::instructions::ID, false),
        ],
        data: AuthorizeBundleDisputeEvidenceV4Args {
            verification_hash,
            page_hashes,
            quorum_verifier_bitmap,
            _reserved: [0; 7],
        }
        .to_bytes(),
    }
}

/// Hash the evidence bytes, excluding the page's funder and lifecycle metadata.
pub fn bundle_dispute_evidence_page_hash(page_bytes: &[u8]) -> Result<[u8; 32], &'static str> {
    let evidence = ambient_auction_api::bundle_verifier_page_hash_bytes(page_bytes)
        .ok_or("invalid verifier page layout")?;
    Ok(solana_sdk::hash::hash(evidence).to_bytes())
}

#[allow(clippy::too_many_arguments)]
pub fn post_bundle_dispute_result_v2(
    target_program_id: Pubkey,
    submitter: Pubkey,
    bundle_escrow: impl Into<BundleDisputeRound>,
    bundle_verifier_page: Pubkey,
    result_hash: [u8; 32],
    posted_output_tokens: u64,
    page_index: u16,
    page_entries: &[ambient_auction_api::BundleVerifierPageV2Entry],
) -> Instruction {
    let (bundle_escrow, dispute) = bundle_escrow.into().addresses(target_program_id);
    let mut instruction = post_bundle_result_v2(
        target_program_id,
        submitter,
        bundle_escrow,
        bundle_verifier_page,
        result_hash,
        posted_output_tokens,
        page_index,
        page_entries,
    );
    instruction
        .accounts
        .push(AccountMeta::new_readonly(dispute, false));
    instruction
}

/// Verify one or two signatures over the same message in a single precompile instruction.
pub fn packed_ed25519_instruction(
    signatures: &[(Pubkey, solana_sdk::signature::Signature)],
    message: &[u8],
) -> Result<Instruction, &'static str> {
    if !(1..=2).contains(&signatures.len()) || message.len() > u16::MAX as usize {
        return Err("invalid Ed25519 signature count or message length");
    }
    if signatures.len() == 2 && signatures[0].0 == signatures[1].0 {
        return Err("duplicate Ed25519 signer");
    }
    let data_start = 2 + signatures.len() * 14;
    let message_offset = data_start + signatures.len() * 96;
    let mut data = Vec::with_capacity(message_offset + message.len());
    data.extend_from_slice(&[signatures.len() as u8, 0]);
    for index in 0..signatures.len() {
        let key_offset = data_start + index * 96;
        for value in [
            (key_offset + 32) as u16,
            u16::MAX,
            key_offset as u16,
            u16::MAX,
            message_offset as u16,
            message.len() as u16,
            u16::MAX,
        ] {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    for (key, signature) in signatures {
        data.extend_from_slice(key.as_ref());
        data.extend_from_slice(signature.as_ref());
    }
    data.extend_from_slice(message);
    Ok(Instruction {
        program_id: solana_sdk::ed25519_program::id(),
        accounts: vec![],
        data,
    })
}
