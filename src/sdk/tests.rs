use super::*;
use ambient_auction_api::{
    AuctionInstruction, BUNDLE_DISPUTE_VERIFIER_PAGE_V2_SEED, BUNDLE_ESCROW_V2_SEED,
    BUNDLE_VERIFIER_PAGE_V2_SEED, BundleJobPricingV4, BundlePricingCommitmentV4Message,
    BundleVerifierPageV2Entry, CONFIG_POLICY_V2_SEED, CONFIG_SEED, CommitAuctionSettlementV3Args,
    ConfigPolicyV2, ConfigPolicyV2Flag, ConfigPolicyV2Flags, ConfigPolicyV2PatchKind,
    InitBundleVerifierPageV2Args, InitConfigPolicyV2Args, InstructionAccounts,
    OpenBundleEscrowV4Args, OpenPricedBundleEscrowV4Args, PlaceBidArgs, PostBundlePricingArgs,
    PostBundleResultV2Args, PostBundleResultV3Args, RequestTier, RequestTierConfigV2,
    RevealBidArgs, SealBundlePricingArgs, SetConfigPolicySmallV3Args, SetConfigPolicyV2Args,
    SlashSmallCreditsArgs, SubmitJobOutputArgs, VerificationVerdictV2, error::AuctionError,
};
use solana_sdk::{
    instruction::{AccountMeta, Instruction, InstructionError},
    pubkey::{MAX_SEED_LEN, Pubkey},
    transaction::TransactionError,
};
use std::net::{IpAddr, Ipv4Addr};

#[test]
fn small_v3_settlement_preserves_v2_data_and_adds_readonly_selection_accounts() {
    let program = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let escrow = Pubkey::new_unique();
    let vote = Pubkey::new_unique();
    let winner = Pubkey::new_unique();
    let ordinary =
        commit_auction_settlement_v2(program, coordinator, escrow, vote, [7; 32], winner, 0);
    let small =
        commit_auction_settlement_small_v3(program, coordinator, escrow, vote, [7; 32], winner);
    assert_eq!(small.data, ordinary.data);
    assert_eq!(small.accounts[..4], ordinary.accounts);
    assert_eq!(
        small.accounts[4..],
        [
            AccountMeta::new_readonly(
                Pubkey::new_from_array(ambient_auction_api::AUCTION_VERIFIERS_HISTORY_ID),
                false
            ),
            AccountMeta::new_readonly(solana_sdk::sysvar::slot_hashes::ID, false),
        ]
    );
}

fn sample_endpoint() -> (IpAddr, u16) {
    (IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 9000)
}

fn sample_reveal_bid_args() -> RevealBidArgs {
    RevealBidArgs {
        price_per_output_token: 77,
        price_hash_seed: [11; 32],
    }
}

fn sample_page_entry() -> BundleVerifierPageV2Entry {
    BundleVerifierPageV2Entry {
        job_id: [7; 32].into(),
        posted_output_tokens: 42,
        accepted_output_tokens: 24,
        assigned_verifiers_token_ranges: [1, 2, 3, 4, 5, 6],
        verifier_reward_tokens: [7, 8, 9],
        verdict: VerificationVerdictV2::Verified,
        verifier_claimed_bitmap: 0b011,
        _reserved: [0; 6],
    }
}

fn sample_pricing_entry(
    job_byte: u8,
    max_output_tokens: u64,
    price_per_output_token: u64,
) -> BundleJobPricingV4 {
    BundleJobPricingV4 {
        job_id: [job_byte; 32].into(),
        max_output_tokens,
        price_per_output_token,
    }
}

fn instruction_pubkeys(instruction: &Instruction) -> Vec<Pubkey> {
    instruction
        .accounts
        .iter()
        .map(|meta| meta.pubkey)
        .collect()
}

fn owned_account_pubkeys(accounts: impl IntoIterator<Item = Pubkey>) -> Vec<Pubkey> {
    accounts.into_iter().collect()
}

fn find_config_policy_for_program(program_id: Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[CONFIG_SEED, CONFIG_POLICY_V2_SEED], &program_id).0
}

fn find_bundle_escrow_for_program(
    program_id: Pubkey,
    payer: Pubkey,
    bundle_hash: [u8; 32],
    bundle_version: u32,
) -> Pubkey {
    Pubkey::find_program_address(
        &[
            BUNDLE_ESCROW_V2_SEED,
            payer.as_ref(),
            bundle_hash.as_ref(),
            bundle_version.to_le_bytes().as_ref(),
        ],
        &program_id,
    )
    .0
}

fn find_bundle_verifier_page_for_program(
    program_id: Pubkey,
    bundle_escrow: Pubkey,
    page_index: u16,
) -> Pubkey {
    Pubkey::find_program_address(
        &[
            BUNDLE_VERIFIER_PAGE_V2_SEED,
            bundle_escrow.as_ref(),
            page_index.to_le_bytes().as_ref(),
        ],
        &program_id,
    )
    .0
}

fn find_bundle_dispute_verifier_page_for_program(
    program_id: Pubkey,
    bundle_escrow: Pubkey,
    page_index: u16,
) -> Pubkey {
    Pubkey::find_program_address(
        &[
            BUNDLE_DISPUTE_VERIFIER_PAGE_V2_SEED,
            bundle_escrow.as_ref(),
            page_index.to_le_bytes().as_ref(),
        ],
        &program_id,
    )
    .0
}

#[test]
fn auction_program_error_decodes_known_custom_error() {
    let decoded = decode_instruction_error(InstructionError::Custom(
        AuctionError::InvalidOpenBundleEscrowV2Args.code(),
    ));

    assert_eq!(
        decoded,
        AuctionProgramError::Known(AuctionError::InvalidOpenBundleEscrowV2Args)
    );
    assert_eq!(
        decoded.to_string(),
        "InvalidOpenBundleEscrowV2Args: Open bundle escrow v2 arguments are invalid"
    );
    assert_eq!(
        decoded.auction_error(),
        Some(AuctionError::InvalidOpenBundleEscrowV2Args)
    );
}

#[test]
fn auction_program_error_preserves_unknown_custom_error() {
    let decoded = decode_instruction_error(InstructionError::Custom(999));

    assert_eq!(decoded, AuctionProgramError::UnknownCustom(999));
    assert_eq!(decoded.to_string(), "Unknown auction custom error code 999");
    assert_eq!(decoded.auction_error(), None);
}

#[test]
fn auction_program_error_preserves_runtime_error() {
    let decoded = decode_instruction_error(InstructionError::InvalidSeeds);

    assert_eq!(
        decoded,
        AuctionProgramError::Runtime(InstructionError::InvalidSeeds)
    );
    assert_eq!(decoded.auction_error(), None);
}

#[test]
fn auction_transaction_error_extracts_instruction_index() {
    let decoded = decode_transaction_error(TransactionError::InstructionError(
        3,
        InstructionError::Custom(AuctionError::InvalidVerifierRewardV2.code()),
    ))
    .unwrap();

    assert_eq!(decoded.instruction_index, 3);
    assert_eq!(
        decoded.error,
        AuctionProgramError::Known(AuctionError::InvalidVerifierRewardV2)
    );
    assert_eq!(
        decoded.to_string(),
        "auction instruction 3 failed: InvalidVerifierRewardV2: Verifier reward data is invalid"
    );
}

#[test]
fn transaction_error_decoders_preserve_non_instruction_errors() {
    assert_eq!(
        decode_transaction_error(TransactionError::AccountNotFound),
        None
    );

    let decoded = decode_transaction_error_with_instructions(
        TransactionError::AccountNotFound,
        &[],
        crate::ID,
    );

    assert_eq!(decoded.instruction_index(), None);
    assert_eq!(decoded.auction_error(), None);
    assert_eq!(
        decoded.transaction_error(),
        Some(&TransactionError::AccountNotFound)
    );
}

#[test]
fn context_aware_error_decodes_matching_auction_program_custom_error() {
    let auction_error = AuctionError::InvalidWinnerNode;
    let instructions = vec![Instruction {
        program_id: crate::ID,
        accounts: Vec::new(),
        data: Vec::new(),
    }];
    let decoded = decode_transaction_error_with_instructions(
        TransactionError::InstructionError(0, InstructionError::Custom(auction_error.code())),
        &instructions,
        crate::ID,
    );

    assert_eq!(decoded.instruction_index(), Some(0));
    assert_eq!(decoded.program_id(), Some(crate::ID));
    assert_eq!(decoded.custom_code(), Some(auction_error.code()));
    assert_eq!(decoded.auction_error(), Some(auction_error));
    assert_eq!(
        decoded.auction_program_error(),
        Some(&AuctionProgramError::Known(auction_error))
    );
    assert_eq!(
        decoded.to_string(),
        format!(
            "auction instruction 0 ({}) failed: {}: {}",
            crate::ID,
            auction_error.name(),
            auction_error.message()
        )
    );
}

#[test]
fn context_aware_error_does_not_decode_non_auction_program_custom_error() {
    let other_program = Pubkey::new_unique();
    let custom_code = AuctionError::InvalidWinnerNode.code();
    let instructions = vec![Instruction {
        program_id: other_program,
        accounts: Vec::new(),
        data: Vec::new(),
    }];
    let decoded = decode_transaction_error_with_instructions(
        TransactionError::InstructionError(0, InstructionError::Custom(custom_code)),
        &instructions,
        crate::ID,
    );

    assert_eq!(decoded.instruction_index(), Some(0));
    assert_eq!(decoded.program_id(), Some(other_program));
    assert_eq!(decoded.custom_code(), Some(custom_code));
    assert_eq!(decoded.auction_error(), None);
    assert_eq!(decoded.auction_program_error(), None);
    assert!(decoded.to_string().contains("instruction 0"));
    assert!(decoded.to_string().contains(&other_program.to_string()));
}

#[test]
fn context_aware_error_preserves_unknown_auction_custom_error() {
    let instructions = vec![Instruction {
        program_id: crate::ID,
        accounts: Vec::new(),
        data: Vec::new(),
    }];
    let decoded = decode_transaction_error_with_instructions(
        TransactionError::InstructionError(0, InstructionError::Custom(999)),
        &instructions,
        crate::ID,
    );

    assert_eq!(decoded.custom_code(), Some(999));
    assert_eq!(decoded.auction_error(), None);
    assert_eq!(
        decoded.auction_program_error(),
        Some(&AuctionProgramError::UnknownCustom(999))
    );
    assert!(
        decoded
            .to_string()
            .contains("Unknown auction custom error code 999")
    );
}

#[test]
fn context_aware_error_preserves_out_of_range_instruction_index() {
    let custom_code = AuctionError::InvalidVerifierRewardV2.code();
    let instructions = vec![Instruction {
        program_id: crate::ID,
        accounts: Vec::new(),
        data: Vec::new(),
    }];
    let decoded = decode_transaction_error_with_instructions(
        TransactionError::InstructionError(3, InstructionError::Custom(custom_code)),
        &instructions,
        crate::ID,
    );

    assert_eq!(decoded.instruction_index(), Some(3));
    assert_eq!(decoded.program_id(), None);
    assert_eq!(decoded.custom_code(), Some(custom_code));
    assert_eq!(decoded.auction_error(), None);
    assert_eq!(decoded.auction_program_error(), None);
    assert!(decoded.to_string().contains("program id unavailable"));
}

#[test]
fn flexible_key_inputs_resolve_to_same_pubkeys() {
    let bundle = Pubkey::new_unique();
    let bundle_bytes = bundle.to_bytes();
    assert_eq!(find_auction(bundle), find_auction(bundle_bytes));
    assert_eq!(find_auction(bundle), find_auction(&bundle_bytes));

    let bidder = Pubkey::new_unique();
    let auction = find_auction(bundle);
    let bidder_bytes = bidder.to_bytes();
    assert_eq!(find_bid(auction, bidder), find_bid(auction, bidder_bytes));
    assert_eq!(find_bid(auction, bidder), find_bid(auction, &bidder_bytes));

    let payer = Pubkey::new_unique();
    let payer_bytes = payer.to_bytes();
    let bundle_hash = [3; 32];
    assert_eq!(
        find_bundle_escrow_v2(crate::ID, payer, bundle_hash, 2),
        find_bundle_escrow_v2(crate::ID, &payer_bytes, bundle_hash, 2)
    );

    let bundle_escrow = find_bundle_escrow_v2(crate::ID, payer, bundle_hash, 2);
    let bundle_escrow_bytes = bundle_escrow.to_bytes();
    assert_eq!(
        find_bundle_verifier_page_v2(crate::ID, bundle_escrow, 3),
        find_bundle_verifier_page_v2(crate::ID, &bundle_escrow_bytes, 3)
    );
    assert_eq!(
        find_bundle_dispute_verifier_page_v2(crate::ID, bundle_escrow, 3),
        find_bundle_dispute_verifier_page_v2(crate::ID, &bundle_escrow_bytes, 3)
    );
}

#[test]
fn bundle_dispute_verifier_page_v2_uses_distinct_seed() {
    let program_id = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let page_index = 3;
    let canonical = find_bundle_verifier_page_v2(program_id, bundle_escrow, page_index);
    let dispute = find_bundle_dispute_verifier_page_v2(program_id, bundle_escrow, page_index);

    assert_ne!(dispute, canonical);
    assert_eq!(
        dispute,
        find_bundle_dispute_verifier_page_for_program(program_id, bundle_escrow, page_index)
    );
}

#[test]
fn init_bundle_verifier_page_v2_uses_canonical_page_pda_and_encoded_args() {
    let forced_program_id = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let page_index = 7;
    let lamports = 12_345;
    let expected_page =
        find_bundle_verifier_page_for_program(forced_program_id, bundle_escrow, page_index);

    let instruction = init_bundle_verifier_page_v2(
        forced_program_id,
        payer,
        bundle_escrow,
        page_index,
        lamports,
    );
    let args = InitBundleVerifierPageV2Args::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(instruction.program_id, forced_program_id);
    assert_eq!(instruction.accounts.len(), 4);
    assert_eq!(instruction.accounts[0].pubkey, payer);
    assert!(instruction.accounts[0].is_signer);
    assert!(instruction.accounts[0].is_writable);
    assert_eq!(instruction.accounts[1].pubkey, bundle_escrow);
    assert!(instruction.accounts[1].is_writable);
    assert_eq!(instruction.accounts[2].pubkey, expected_page);
    assert!(instruction.accounts[2].is_writable);
    assert_eq!(
        instruction.accounts[3].pubkey,
        Pubkey::new_from_array(solana_system_interface::program::ID.to_bytes())
    );
    assert_eq!(args.bundle_verifier_page_lamports, lamports);
    assert_eq!(args.page_index, page_index);
}

#[test]
fn init_bundle_dispute_verifier_page_v2_uses_staging_page_pda() {
    let program_id = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let page_index = 7;
    let lamports = 12_345;
    let expected_page =
        find_bundle_dispute_verifier_page_for_program(program_id, bundle_escrow, page_index);

    let instruction = init_bundle_dispute_verifier_page_v2(
        program_id,
        payer,
        bundle_escrow,
        page_index,
        lamports,
    );
    let args = InitBundleVerifierPageV2Args::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(instruction.accounts[2].pubkey, expected_page);
    assert!(instruction.accounts[2].is_writable);
    assert_eq!(args.bundle_verifier_page_lamports, lamports);
    assert_eq!(args.page_index, page_index);
}

#[test]
fn verifier_selection_builders_use_initial_and_replacement_accounts() {
    let program_id = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();

    let initial = select_initial_bundle_verifiers_v2(program_id, bundle_escrow);
    assert_eq!(initial.program_id, program_id);
    assert_eq!(
        initial.data,
        vec![AuctionInstruction::SelectBundleVerifiersV2 as u8]
    );
    assert_eq!(initial.accounts.len(), 3);
    assert_eq!(initial.accounts[0].pubkey, bundle_escrow);
    assert!(initial.accounts[0].is_writable);
    assert!(!initial.accounts[0].is_signer);
    assert_eq!(
        initial.accounts[1],
        solana_sdk::instruction::AccountMeta::new_readonly(
            Pubkey::new_from_array(ambient_auction_api::AUCTION_VERIFIERS_HISTORY_ID),
            false,
        )
    );
    assert_eq!(
        initial.accounts[2],
        solana_sdk::instruction::AccountMeta::new_readonly(
            solana_sdk::sysvar::slot_hashes::ID,
            false,
        )
    );

    let replacement = select_replacement_bundle_verifiers_v2(program_id, bundle_escrow);
    assert_eq!(replacement.data, initial.data);
    assert_eq!(replacement.accounts.len(), 4);
    assert_eq!(replacement.accounts[..3], initial.accounts[..]);
    assert_eq!(
        replacement.accounts[3].pubkey,
        find_bundle_verification_dispute_v2(program_id, bundle_escrow)
    );
    assert!(replacement.accounts[3].is_writable);
    assert!(!replacement.accounts[3].is_signer);
}

#[test]
fn disputed_finalize_emits_staging_canonical_pairs_with_exact_access() {
    let program_id = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let winner_node = Pubkey::new_unique();
    let requester_refund_recipient = Pubkey::new_unique();
    let bond_refund_recipient = Pubkey::new_unique();
    let staging0 = Pubkey::new_unique();
    let canonical0 = Pubkey::new_unique();
    let staging1 = Pubkey::new_unique();
    let canonical1 = Pubkey::new_unique();
    let verification_hash = [9; 32];
    let pairs = [(staging0, canonical0), (staging1, canonical1)];

    let instruction = finalize_disputed_bundle_verification_v2(
        program_id,
        coordinator,
        bundle_escrow,
        winner_node,
        requester_refund_recipient,
        bond_refund_recipient,
        verification_hash,
        29,
        17,
        VerificationVerdictV2::Verified,
        0b101,
        &pairs,
    );
    let ordinary = finalize_bundle_verification_v2(
        program_id,
        coordinator,
        bundle_escrow,
        winner_node,
        requester_refund_recipient,
        verification_hash,
        29,
        17,
        VerificationVerdictV2::Verified,
        0b101,
        &[],
    );

    assert_eq!(instruction.data, ordinary.data);
    assert_eq!(
        instruction_pubkeys(&instruction),
        vec![
            coordinator,
            bundle_escrow,
            winner_node,
            requester_refund_recipient,
            solana_sdk::sysvar::instructions::ID,
            find_config_policy_for_program(program_id),
            find_bundle_verification_dispute_v2(program_id, bundle_escrow),
            bond_refund_recipient,
            solana_sdk::incinerator::ID,
            staging0,
            canonical0,
            staging1,
            canonical1,
        ]
    );
    assert_eq!(
        instruction
            .accounts
            .iter()
            .map(|meta| meta.is_writable)
            .collect::<Vec<_>>(),
        vec![
            true, true, true, true, false, true, true, true, true, false, true, false, true
        ]
    );
}

#[test]
fn init_bundle_plan_matches_builder_and_find_helpers() {
    let payer = Pubkey::new_unique();
    let (planned_instruction, account_keys) =
        init_bundle_plan(payer, RequestTier::Standard, RequestTier::Pro, 11, 12);
    let instruction = init_bundle(payer, RequestTier::Standard, RequestTier::Pro, 11, 12);

    assert_eq!(planned_instruction, instruction);
    assert_eq!(account_keys.payer, payer);
    assert_eq!(
        account_keys.bundle,
        find_root_bundle(RequestTier::Standard, RequestTier::Pro)
    );
    assert_eq!(
        account_keys.registry,
        find_bundle_registry(RequestTier::Standard, RequestTier::Pro)
    );
    assert_eq!(
        account_keys.system_program,
        Pubkey::new_from_array(solana_system_interface::program::ID.to_bytes())
    );
    assert_eq!(instruction.accounts[1].pubkey, account_keys.bundle);
    assert_eq!(instruction.accounts[2].pubkey, account_keys.registry);
    assert_eq!(
        owned_account_pubkeys(account_keys.as_accounts().iter_owned()),
        instruction_pubkeys(&instruction)
    );
}

#[test]
fn request_job_plan_matches_builder_and_find_helpers() {
    let authority = Pubkey::new_unique();
    let bundle_key = find_root_bundle(RequestTier::Eco, RequestTier::Small);
    let seed = [5; MAX_SEED_LEN];
    let input_data_account = Some(Pubkey::new_unique());

    let (planned_instruction, account_keys) = request_job_plan(
        authority,
        [1; 32],
        Some([2; 16]),
        seed,
        100,
        200,
        300,
        400,
        bundle_key,
        500,
        RequestTier::Eco,
        RequestTier::Small,
        input_data_account,
        None,
    );
    let instruction = request_job(
        authority,
        [1; 32],
        Some([2; 16]),
        seed,
        100,
        200,
        300,
        400,
        bundle_key,
        500,
        RequestTier::Eco,
        RequestTier::Small,
        input_data_account,
        None,
    );

    assert_eq!(planned_instruction, instruction);
    assert_eq!(account_keys.payer, authority);
    assert_eq!(
        account_keys.job_request,
        find_job_request(authority, RequestTier::Eco, RequestTier::Small, seed)
    );
    assert_eq!(
        account_keys.registry,
        find_bundle_registry(RequestTier::Eco, RequestTier::Small)
    );
    assert_eq!(account_keys.input_data, input_data_account.unwrap());
    assert_eq!(
        account_keys.system_program,
        Pubkey::new_from_array(solana_system_interface::program::ID.to_bytes())
    );
    assert_eq!(account_keys.bundle_auction_account_pairs[0], bundle_key);
    assert_eq!(
        account_keys.bundle_auction_account_pairs[1],
        find_auction(bundle_key)
    );
    assert_eq!(
        account_keys.bundle_auction_account_pairs[2],
        find_child_bundle(bundle_key)
    );
    assert_eq!(
        account_keys.bundle_auction_account_pairs[3],
        find_auction(account_keys.bundle_auction_account_pairs[2])
    );
    assert_eq!(instruction.accounts[1].pubkey, account_keys.job_request);
    assert_eq!(instruction.accounts[2].pubkey, account_keys.registry);
    assert_eq!(
        instruction.accounts[5],
        solana_sdk::instruction::AccountMeta::new(find_config(), false)
    );
    {
        assert_eq!(
            instruction.accounts[6].pubkey,
            account_keys.bundle_auction_account_pairs[0]
        );
        assert_eq!(
            instruction.accounts[7].pubkey,
            account_keys.bundle_auction_account_pairs[1]
        );
        assert_eq!(
            instruction.accounts[8].pubkey,
            account_keys.bundle_auction_account_pairs[2]
        );
        assert_eq!(
            instruction.accounts[9].pubkey,
            account_keys.bundle_auction_account_pairs[3]
        );
    }
    assert_eq!(
        instruction.accounts.last().unwrap().pubkey,
        account_keys.last_bundle
    );
    assert_eq!(
        owned_account_pubkeys(account_keys.as_accounts().iter_owned()),
        instruction_pubkeys(&instruction)
    );
}

#[test]
fn place_bid_plan_matches_builder_and_find_helpers() {
    let authority = Pubkey::new_unique();
    let auction = Pubkey::new_unique();
    let endpoint = sample_endpoint();
    let (planned_instruction, account_keys) = place_bid_plan(
        &authority,
        auction.to_bytes(),
        99,
        [8; 32],
        endpoint,
        Some([9; 32]),
    );
    let instruction = place_bid(authority, auction, 99, [8; 32], endpoint, Some([9; 32]));
    let planned_args = PlaceBidArgs::try_from(&planned_instruction.data[1..]).unwrap();
    let instruction_args = PlaceBidArgs::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(planned_instruction.accounts, instruction.accounts);
    assert_eq!(planned_args.price_hash, instruction_args.price_hash);
    assert_eq!(planned_args.authority, instruction_args.authority);
    assert_eq!(std::net::IpAddr::from(planned_args.ip), endpoint.0);
    assert_eq!(std::net::IpAddr::from(instruction_args.ip), endpoint.0);
    assert_eq!(planned_args.port, endpoint.1);
    assert_eq!(instruction_args.port, endpoint.1);
    assert_eq!(
        planned_args.encryption_node_public_key,
        instruction_args.encryption_node_public_key
    );
    assert_eq!(account_keys.payer, authority);
    assert_eq!(account_keys.bid, find_bid(auction, authority));
    assert_eq!(account_keys.auction, auction);
    assert_eq!(instruction.accounts[1].pubkey, account_keys.bid);
    assert_eq!(
        owned_account_pubkeys(account_keys.as_accounts().iter_owned()),
        instruction_pubkeys(&instruction)
    );
}

#[test]
fn reveal_bid_plan_matches_builder_and_find_helpers() {
    let bidder = Pubkey::new_unique();
    let bundle = Pubkey::new_unique();
    let auction = find_auction(bundle);
    let vote_account = Pubkey::new_unique();
    let vote_authority = Pubkey::new_unique();
    let args = sample_reveal_bid_args();

    let (planned_instruction, account_keys) = reveal_bid_plan(
        bidder.to_bytes(),
        &auction,
        bundle,
        &vote_account,
        vote_authority.to_bytes(),
        args,
    );
    let instruction = reveal_bid(bidder, auction, bundle, vote_account, vote_authority, args);

    assert_eq!(planned_instruction, instruction);
    assert_eq!(account_keys.bid_authority, bidder);
    assert_eq!(account_keys.bid, find_bid(auction, bidder));
    assert_eq!(account_keys.auction, auction);
    assert_eq!(account_keys.bundle, bundle);
    assert_eq!(account_keys.vote_account, vote_account);
    assert_eq!(account_keys.vote_authority, vote_authority);
    assert_eq!(instruction.accounts[1].pubkey, account_keys.bid);
    assert_eq!(
        owned_account_pubkeys(account_keys.as_accounts().iter_owned()),
        instruction_pubkeys(&instruction)
    );
}

#[test]
fn submit_job_plan_matches_builder_and_find_helpers() {
    let authority = Pubkey::new_unique();
    let bundle = Pubkey::new_unique();
    let job_request = Pubkey::new_unique();
    let output_data_account = Some(Pubkey::new_unique());
    let args = SubmitJobOutputArgs {
        output_token_count: 1,
        input_token_count: 2,
        merkle_root: [3; 32],
        output_hash: [4; 32],
        merkle_root_iv: [5; 16],
        output_hash_iv: [6; 16],
        encryption_node_publickey: [7; 32],
    };

    let (planned_instruction, account_keys) = submit_job_plan(
        &authority,
        bundle.to_bytes(),
        &job_request,
        args,
        output_data_account,
    );
    let instruction = submit_job(authority, bundle, job_request, args, output_data_account);

    assert_eq!(planned_instruction, instruction);
    assert_eq!(account_keys.bid_authority, authority);
    assert_eq!(account_keys.bundle, bundle);
    assert_eq!(account_keys.job_request, job_request);
    assert_eq!(account_keys.auction, find_auction(bundle));
    assert_eq!(account_keys.bid, find_bid(account_keys.auction, authority));
    assert_eq!(
        account_keys.output_data_account,
        output_data_account.unwrap()
    );
    assert_eq!(instruction.accounts[3].pubkey, account_keys.bid);
    assert_eq!(instruction.accounts[4].pubkey, account_keys.auction);
    assert_eq!(
        owned_account_pubkeys(account_keys.as_accounts().iter_owned()),
        instruction_pubkeys(&instruction)
    );
}

#[test]
fn open_bundle_escrow_v4_plan_matches_builder_and_find_helpers() {
    let payer = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let requester_refund_recipient = Pubkey::new_unique();
    let bundle_hash = [4; 32];

    let (planned_instruction, account_keys) = open_bundle_escrow_v4_plan(
        crate::ID,
        payer.to_bytes(),
        2,
        RequestTier::Pro,
        bundle_hash,
        &coordinator,
        requester_refund_recipient.to_bytes(),
        100,
        200,
        300,
        1,
    );
    let instruction = open_bundle_escrow_v4(
        crate::ID,
        payer,
        2,
        RequestTier::Pro,
        bundle_hash,
        coordinator,
        requester_refund_recipient,
        100,
        200,
        300,
        1,
    );

    assert_eq!(planned_instruction, instruction);
    assert_eq!(account_keys.payer, payer);
    assert_eq!(
        account_keys.bundle_escrow,
        find_bundle_escrow_v2(crate::ID, payer, bundle_hash, 2)
    );
    assert_eq!(account_keys.config_policy, find_config_policy_v2(crate::ID));
    assert_eq!(instruction.accounts[1].pubkey, account_keys.bundle_escrow);
    assert_eq!(instruction.accounts[2].pubkey, account_keys.config_policy);
    assert_eq!(
        owned_account_pubkeys(account_keys.as_accounts().iter_owned()),
        instruction_pubkeys(&instruction)
    );

    let args = OpenBundleEscrowV4Args::try_from(&instruction.data[1..]).unwrap();
    assert_eq!(args.reward_tier, u64::from(RequestTier::Pro));
    assert_eq!(args.total_input_tokens, 100);
    assert_eq!(args.max_output_tokens, 200);
    assert_eq!(args.escrow_lamports, 300);
}

#[test]
fn bundle_pricing_commitment_v4_hashes_the_canonical_message() {
    let bundle_hash = [4; 32];
    let entries = [
        sample_pricing_entry(1, 100, 7),
        sample_pricing_entry(2, 200, 11),
    ];
    let message = BundlePricingCommitmentV4Message::new(bundle_hash, &entries).unwrap();
    let expected = solana_sdk::hash::hashv(&[message.as_bytes()]).to_bytes();

    assert_eq!(
        bundle_pricing_commitment_v4(bundle_hash, &entries),
        Some(expected)
    );
    assert_eq!(bundle_pricing_commitment_v4(bundle_hash, &[]), None);
}

#[test]
fn open_priced_bundle_escrow_v4_plan_matches_builder_and_encodes_commitment() {
    let payer = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let requester_refund_recipient = Pubkey::new_unique();
    let bundle_hash = [5; 32];
    let pricing_commitment = [6; 32];

    let (planned_instruction, account_keys) = open_priced_bundle_escrow_v4_plan(
        crate::ID,
        payer.to_bytes(),
        3,
        RequestTier::Pro,
        bundle_hash,
        coordinator,
        requester_refund_recipient.to_bytes(),
        101,
        202,
        303,
        2,
        pricing_commitment,
    );
    let instruction = open_priced_bundle_escrow_v4(
        crate::ID,
        payer,
        3,
        RequestTier::Pro,
        bundle_hash,
        coordinator,
        requester_refund_recipient,
        101,
        202,
        303,
        2,
        pricing_commitment,
    );

    assert_eq!(planned_instruction, instruction);
    assert_eq!(
        instruction.data[0],
        AuctionInstruction::OpenPricedBundleEscrowV4 as u8
    );
    assert_eq!(
        account_keys.bundle_escrow,
        find_bundle_escrow_v2(crate::ID, payer, bundle_hash, 3)
    );
    assert_eq!(
        owned_account_pubkeys(account_keys.as_accounts().iter_owned()),
        instruction_pubkeys(&instruction)[..4]
    );
    assert_eq!(
        instruction.accounts[4..],
        [AccountMeta::new(requester_refund_recipient, false)]
    );

    let args = OpenPricedBundleEscrowV4Args::try_from(&instruction.data[1..]).unwrap();
    assert_eq!(args.expected_page_count, 2);
    assert_eq!(args.pricing_commitment, pricing_commitment);
}

#[test]
fn post_bundle_pricing_derives_page_and_zero_pads_entries() {
    let program_id = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let entries = [
        sample_pricing_entry(1, 100, 7),
        sample_pricing_entry(2, 200, 11),
    ];

    let instruction = post_bundle_pricing(program_id, coordinator, bundle_escrow, 1, &entries);
    let args = PostBundlePricingArgs::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(instruction.program_id, program_id);
    assert_eq!(
        instruction.data[0],
        AuctionInstruction::PostBundlePricing as u8
    );
    assert_eq!(instruction.accounts.len(), 3);
    assert_eq!(instruction.accounts[0].pubkey, coordinator);
    assert!(instruction.accounts[0].is_signer);
    assert!(!instruction.accounts[0].is_writable);
    assert_eq!(instruction.accounts[1].pubkey, bundle_escrow);
    assert!(instruction.accounts[1].is_writable);
    assert_eq!(
        instruction.accounts[2].pubkey,
        find_bundle_verifier_page_v2(program_id, bundle_escrow, 1)
    );
    assert!(instruction.accounts[2].is_writable);
    assert_eq!(args.page_index, 1);
    assert_eq!(args.pricing_entry_count, 2);
    assert_eq!(&args.pricing_entries[..2], &entries);
    assert_eq!(
        args.pricing_entries[2..],
        [BundleJobPricingV4::default();
            ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGE_V2_ENTRIES - 2]
    );
}

#[test]
fn flux_pricing_uses_the_same_page_and_preserves_the_exact_amount() {
    let program = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let escrow = Pubkey::new_unique();
    let entries = [sample_pricing_entry(1, 512, 22)];
    let flux = ambient_auction_api::FluxPagePricing {
        job_bitmap: 1,
        micro_lamports: [48_000, 0, 0, 0, 0, 0],
        ..Default::default()
    };
    let ordinary = post_bundle_pricing(program, coordinator, escrow, 1, &entries);
    let exact = post_flux_bundle_pricing(program, coordinator, escrow, 1, &entries, flux);
    assert_eq!(exact.program_id, program);
    assert_eq!(exact.accounts, ordinary.accounts);
    assert_eq!(exact.data[0], AuctionInstruction::PostBundlePricing as u8);
    let args = ambient_auction_api::PostFluxBundlePricingArgs::try_from(&exact.data[1..]).unwrap();
    assert_eq!(
        args.pricing,
        PostBundlePricingArgs::try_from(&ordinary.data[1..]).unwrap()
    );
    assert_eq!(args.flux, flux);
}

#[test]
fn flux_claim_and_withdrawal_use_the_recorded_miners_balance() {
    let program = Pubkey::new_unique();
    let miner = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let escrow = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let balance =
        Pubkey::find_program_address(&[b"miner_flux_balance", miner.as_ref()], &program).0;
    assert_eq!(miner_flux_balance_address(program, miner), balance);
    let claim = claim_flux_earnings(program, payer, escrow, miner, refund);
    assert_eq!(claim.program_id, program);
    assert_eq!(claim.data, [41]);
    assert_eq!(
        claim.accounts,
        [
            AccountMeta::new(payer, true),
            AccountMeta::new(escrow, false),
            AccountMeta::new(balance, false),
            AccountMeta::new(refund, false),
            AccountMeta::new_readonly(solana_system_interface::program::ID, false),
        ]
    );
    let direct = claim_flux_earnings_to_balance(program, payer, escrow, miner);
    assert_eq!(direct.data, claim.data);
    assert_eq!(direct.program_id, program);
    assert_eq!(direct.accounts[..3], claim.accounts[..3]);
    assert_eq!(direct.accounts[3..], claim.accounts[4..]);
    let withdraw = withdraw_flux_earnings(program, miner);
    assert_eq!(withdraw.program_id, program);
    assert_eq!(withdraw.data, [42]);
    assert_eq!(
        withdraw.accounts,
        [
            AccountMeta::new(miner, true),
            AccountMeta::new(balance, false)
        ]
    );
}

#[test]
fn bundle_refunds_and_dispute_bonds_have_independent_permissionless_claims() {
    let program = Pubkey::new_unique();
    let escrow = Pubkey::new_unique();
    let dispute = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let request = claim_bundle_refund(program, escrow, refund);
    assert_eq!(request.program_id, program);
    assert_eq!(request.data, [43]);
    assert_eq!(
        request.accounts,
        [
            AccountMeta::new(escrow, false),
            AccountMeta::new(refund, false)
        ]
    );

    let bond = claim_dispute_bond(program, dispute, refund);
    assert_eq!(bond.program_id, program);
    assert_eq!(bond.data, [44]);
    assert_eq!(
        bond.accounts,
        [
            AccountMeta::new(dispute, false),
            AccountMeta::new(refund, false),
            AccountMeta::new(solana_sdk::incinerator::ID, false),
        ]
    );
    let burn = burn_dispute_bond(program, dispute);
    assert_eq!(burn.program_id, program);
    assert_eq!(burn.data, bond.data);
    assert_eq!(
        burn.accounts,
        [bond.accounts[0].clone(), bond.accounts[2].clone()]
    );
}

#[test]
fn a_second_dispute_uses_its_own_address_throughout_the_dispute() {
    use ambient_auction_api::{
        BUNDLE_VERIFICATION_DISPUTE_V2_SEED, BundleVerificationDisputeV2Kind,
    };
    let program = Pubkey::new_unique();
    let escrow = Pubkey::new_unique();
    let wallet = Pubkey::new_unique();
    let round = 512_u32;
    let expected = Pubkey::find_program_address(
        &[
            BUNDLE_VERIFICATION_DISPUTE_V2_SEED,
            escrow.as_ref(),
            &round.to_le_bytes(),
        ],
        &program,
    )
    .0;
    let original = Pubkey::find_program_address(
        &[BUNDLE_VERIFICATION_DISPUTE_V2_SEED, escrow.as_ref()],
        &program,
    )
    .0;
    assert_eq!(
        find_bundle_verification_dispute_v2_for_round(program, escrow, 0),
        original
    );
    assert_eq!(
        find_bundle_verification_dispute_v2_for_round(program, escrow, round),
        expected
    );
    let kind = BundleVerificationDisputeV2Kind::PaidVerdictDispute;
    let old = dispute_bundle_verification_v2(program, wallet, escrow, wallet, kind);
    let selected_round = (escrow, round);
    let new = dispute_bundle_verification_v2(program, wallet, selected_round, wallet, kind);
    assert_eq!(old.accounts[2], AccountMeta::new(original, false));
    assert_eq!(new.accounts[2], AccountMeta::new(expected, false));
    assert_eq!(old.data.len(), 9);
    assert_eq!(&new.data[..9], old.data);
    assert_eq!(&new.data[9..], round.to_le_bytes());
    let page = find_bundle_dispute_verifier_page_v2(program, escrow, 0);
    let hashes = [[3; 32]; ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGES as usize];
    let entries = [sample_page_entry()];
    let select = select_replacement_bundle_verifiers_v2(program, selected_round);
    let paid = select_paid_replacement_v2(program, selected_round, wallet);
    let expire = expire_disputed_bundle_escrow_v2(program, selected_round, wallet, wallet, None);
    let auth =
        authorize_bundle_dispute_evidence_v4(program, wallet, selected_round, [1; 32], hashes, 3);
    let post = post_bundle_dispute_result_v2(
        program,
        wallet,
        selected_round,
        page,
        [1; 32],
        42,
        0,
        &entries,
    );
    let small = post_small_bundle_dispute_result_v4(
        program,
        wallet,
        selected_round,
        page,
        [1; 32],
        42,
        0,
        &entries,
        &[12],
    );
    let finalize = finalize_disputed_bundle_verification_v2(
        program,
        wallet,
        selected_round,
        wallet,
        wallet,
        wallet,
        [1; 32],
        24,
        22,
        VerificationVerdictV2::Verified,
        3,
        &[(page, find_bundle_verifier_page_v2(program, escrow, 0))],
    );
    for meta in [
        &select.accounts[3],
        &paid.accounts[3],
        &expire.accounts[3],
        &auth.accounts[2],
        &finalize.accounts[6],
    ] {
        assert_eq!(meta, &new.accounts[2]);
    }
    for instruction in [post, small] {
        assert_eq!(instruction.accounts[3], AccountMeta::new(page, false));
        assert_eq!(
            instruction.accounts[4],
            AccountMeta::new_readonly(expected, false)
        );
    }
}

#[test]
fn finalize_with_flux_remainder_preserves_all_account_privileges() {
    let program = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let escrow = Pubkey::new_unique();
    let winner = Pubkey::new_unique();
    let refund = Pubkey::new_unique();
    let pages = [AccountMeta::new_readonly(Pubkey::new_unique(), false)];
    let ordinary = finalize_bundle_verification_v2_with_remaining_accounts(
        program,
        coordinator,
        escrow,
        winner,
        refund,
        [8; 32],
        512,
        22,
        VerificationVerdictV2::Verified,
        3,
        &pages,
    );
    let args = ambient_auction_api::FinalizeBundleVerificationV2Args::try_from(&ordinary.data[1..])
        .unwrap()
        .with_flux_remainder(48_000);
    let ix = finalize_bundle_verification_v2_with_args(
        program,
        coordinator,
        escrow,
        winner,
        refund,
        args,
        &pages,
    );
    assert_eq!(ix.program_id, program);
    assert_eq!(ix.accounts, ordinary.accounts);
    assert_eq!(ix.data[0], ordinary.data[0]);
    assert_ne!(ix.data, ordinary.data);
    assert_eq!(
        ambient_auction_api::FinalizeBundleVerificationV2Args::try_from(&ix.data[1..]).unwrap(),
        args
    );
    let bond_refund = Pubkey::new_unique();
    let pairs = [(Pubkey::new_unique(), Pubkey::new_unique())];
    let disputed = finalize_disputed_bundle_verification_v2_with_args(
        program,
        coordinator,
        escrow,
        winner,
        refund,
        bond_refund,
        args,
        &pairs,
    );
    assert_eq!(disputed.data, ix.data);
    assert_eq!(
        &disputed.accounts[6..],
        &[
            AccountMeta::new(find_bundle_verification_dispute_v2(program, escrow), false),
            AccountMeta::new(bond_refund, false),
            AccountMeta::new(solana_sdk::incinerator::ID, false),
            AccountMeta::new_readonly(pairs[0].0, false),
            AccountMeta::new(pairs[0].1, false),
        ]
    );
}

#[test]
fn seal_bundle_pricing_preserves_read_only_page_order() {
    let program_id = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let pages = [Pubkey::new_unique(), Pubkey::new_unique()];

    let instruction = seal_bundle_pricing(program_id, coordinator, bundle_escrow, &pages);
    let args = SealBundlePricingArgs::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(instruction.program_id, program_id);
    assert_eq!(
        instruction.data[0],
        AuctionInstruction::SealBundlePricing as u8
    );
    assert_eq!(args._reserved, [0; 8]);
    assert_eq!(instruction.accounts[0].pubkey, coordinator);
    assert!(instruction.accounts[0].is_signer);
    assert!(!instruction.accounts[0].is_writable);
    assert_eq!(instruction.accounts[1].pubkey, bundle_escrow);
    assert!(instruction.accounts[1].is_writable);
    assert_eq!(instruction.accounts[2].pubkey, pages[0]);
    assert_eq!(instruction.accounts[3].pubkey, pages[1]);
    assert!(!instruction.accounts[2].is_writable);
    assert!(!instruction.accounts[3].is_writable);
}

#[test]
fn commit_auction_settlement_v3_uses_v2_accounts_without_a_clearing_price() {
    let program_id = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let winner_vote_account = Pubkey::new_unique();
    let winner_node = Pubkey::new_unique();

    let instruction = commit_auction_settlement_v3(
        program_id,
        coordinator,
        bundle_escrow,
        winner_vote_account,
        [8; 32],
        winner_node,
    );
    let args = CommitAuctionSettlementV3Args::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(instruction.program_id, program_id);
    assert_eq!(
        instruction.data[0],
        AuctionInstruction::CommitAuctionSettlementV3 as u8
    );
    assert_eq!(
        instruction_pubkeys(&instruction),
        vec![
            coordinator,
            bundle_escrow,
            find_config_policy_v2(program_id),
            winner_vote_account,
        ]
    );
    assert_eq!(args.auction_hash, [8; 32]);
    assert_eq!(args.winner_node_pubkey, winner_node.to_bytes());
    assert!(!instruction.accounts[0].is_writable);
    assert!(instruction.accounts[1].is_writable);
    assert!(!instruction.accounts[2].is_writable);
    assert!(!instruction.accounts[3].is_writable);
}

#[test]
#[should_panic(expected = "pricing page must contain at least one entry")]
fn post_bundle_pricing_rejects_empty_pages() {
    post_bundle_pricing(
        crate::ID,
        Pubkey::new_unique(),
        Pubkey::new_unique(),
        0,
        &[],
    );
}

#[test]
#[should_panic(expected = "bundle pricing exceeds verifier page capacity")]
fn seal_bundle_pricing_rejects_too_many_pages() {
    seal_bundle_pricing(
        crate::ID,
        Pubkey::new_unique(),
        Pubkey::new_unique(),
        &[Pubkey::new_unique(); ambient_auction_api::MAX_BUNDLE_VERIFIER_PAGES as usize + 1],
    );
}

#[test]
fn post_bundle_result_v2_keeps_page_account_and_encoded_entries() {
    let authority = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let bundle_verifier_page = Pubkey::new_unique();
    let entry = sample_page_entry();

    let instruction = post_bundle_result_v2(
        crate::ID,
        authority,
        bundle_escrow,
        bundle_verifier_page,
        [8; 32],
        55,
        3,
        &[entry],
    );
    let args = PostBundleResultV2Args::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(instruction.accounts.len(), 4);
    assert_eq!(instruction.accounts[0].pubkey, authority);
    assert_eq!(instruction.accounts[1].pubkey, bundle_escrow);
    assert_eq!(
        instruction.accounts[2].pubkey,
        find_config_policy_v2(crate::ID)
    );
    assert_eq!(instruction.accounts[3].pubkey, bundle_verifier_page);
    assert_eq!(args.result_hash, [8; 32]);
    assert_eq!(args.posted_output_tokens, 55);
    assert_eq!(args.page_index, 3);
    assert_eq!(args.page_entry_count, 1);
    assert_eq!(args.page_entries[0], entry);

    let small = post_bundle_result_v3(
        crate::ID,
        authority,
        bundle_escrow,
        bundle_verifier_page,
        [8; 32],
        55,
        3,
        &[entry],
        &[123],
    );
    assert_eq!(small.data.len(), 865);
    assert_eq!(small.data[0], AuctionInstruction::PostBundleResultV2 as u8);
    assert_eq!(&small.data[1..817], &instruction.data[1..]);
    assert_eq!(&small.data[817..825], &123u64.to_le_bytes());
    assert_eq!(small.accounts, instruction.accounts);
    let small_args = PostBundleResultV3Args::try_from(&small.data[1..]).unwrap();
    assert_eq!(small_args.input_tokens, [123, 0, 0, 0, 0, 0]);

    let disputed = post_small_bundle_dispute_result_v4(
        crate::ID,
        authority,
        bundle_escrow,
        bundle_verifier_page,
        [8; 32],
        55,
        3,
        &[entry],
        &[123],
    );
    assert_eq!(disputed.data, small.data);
    assert_eq!(disputed.accounts.len(), 5);
    assert_eq!(&disputed.accounts[..4], &small.accounts);
    assert_eq!(
        disputed.accounts[4],
        AccountMeta::new_readonly(
            find_bundle_verification_dispute_v2(crate::ID, bundle_escrow),
            false,
        )
    );
}

#[test]
fn post_bundle_result_v2_legacy_omits_page_account_and_uses_zero_page_fields() {
    let authority = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();

    let instruction =
        post_bundle_result_v2_legacy(crate::ID, authority, bundle_escrow, [9; 32], 66);
    let args = PostBundleResultV2Args::try_from(&instruction.data[1..]).unwrap();

    assert_eq!(instruction.accounts.len(), 3);
    assert_eq!(instruction.accounts[0].pubkey, authority);
    assert_eq!(instruction.accounts[1].pubkey, bundle_escrow);
    assert_eq!(
        instruction.accounts[2].pubkey,
        find_config_policy_v2(crate::ID)
    );
    assert_eq!(args.result_hash, [9; 32]);
    assert_eq!(args.posted_output_tokens, 66);
    assert_eq!(args.page_index, 0);
    assert_eq!(args.page_entry_count, 0);
    assert_eq!(
        args.page_entries,
        [BundleVerifierPageV2Entry::default();
            ambient_auction_api::BUNDLE_VERIFIER_PAGE_V2_MAX_ENTRIES]
    );
}

#[test]
fn v2_key_helpers_accept_explicit_program_id() {
    let forced_program_id = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let bundle_hash = [4; 32];

    let expected_config_policy = find_config_policy_for_program(forced_program_id);
    let expected_bundle_escrow =
        find_bundle_escrow_for_program(forced_program_id, payer, bundle_hash, 2);

    assert_eq!(
        find_config_policy_v2(forced_program_id),
        expected_config_policy
    );
    assert_eq!(
        find_bundle_escrow_v2(forced_program_id, payer, bundle_hash, 2),
        expected_bundle_escrow
    );
    assert_ne!(find_config_policy_v2(crate::ID), expected_config_policy);
    assert_ne!(
        find_bundle_escrow_v2(crate::ID, payer, bundle_hash, 2),
        expected_bundle_escrow
    );
}

#[test]
fn open_bundle_escrow_v4_plan_supports_explicit_program_id() {
    let forced_program_id = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let coordinator = Pubkey::new_unique();
    let requester_refund_recipient = Pubkey::new_unique();
    let bundle_hash = [4; 32];

    let (planned_instruction, account_keys) = open_bundle_escrow_v4_plan(
        forced_program_id,
        payer.to_bytes(),
        2,
        RequestTier::Pro,
        bundle_hash,
        &coordinator,
        requester_refund_recipient.to_bytes(),
        100,
        200,
        300,
        1,
    );
    let instruction = open_bundle_escrow_v4(
        forced_program_id,
        payer,
        2,
        RequestTier::Pro,
        bundle_hash,
        coordinator,
        requester_refund_recipient,
        100,
        200,
        300,
        1,
    );
    let expected_bundle_escrow =
        find_bundle_escrow_for_program(forced_program_id, payer, bundle_hash, 2);
    let expected_config_policy = find_config_policy_for_program(forced_program_id);

    assert_eq!(planned_instruction, instruction);
    assert_eq!(instruction.program_id, forced_program_id);
    assert_eq!(account_keys.bundle_escrow, expected_bundle_escrow);
    assert_eq!(account_keys.config_policy, expected_config_policy);
    assert_eq!(instruction.accounts[1].pubkey, expected_bundle_escrow);
    assert_eq!(instruction.accounts[2].pubkey, expected_config_policy);
}

#[test]
fn v2_instruction_builders_accept_explicit_program_id() {
    let forced_program_id = Pubkey::new_unique();
    let expected_config_policy = find_config_policy_for_program(forced_program_id);
    let payer = Pubkey::new_unique();
    let authority = Pubkey::new_unique();
    let service_authority = Pubkey::new_unique();
    let bundle_escrow = Pubkey::new_unique();
    let winner_vote_account = Pubkey::new_unique();
    let winner_node = Pubkey::new_unique();
    let refund_recipient = Pubkey::new_unique();
    let verifier_page = Pubkey::new_unique();
    let verifier_vote_account = Pubkey::new_unique();
    let vote_authority = Pubkey::new_unique();

    let init_config_policy = init_config_policy_v2(
        forced_program_id,
        payer,
        11,
        authority,
        service_authority,
        ConfigPolicyV2::default(),
    );
    assert_eq!(init_config_policy.program_id, forced_program_id);
    assert_eq!(init_config_policy.accounts[0].pubkey, payer);
    assert_eq!(
        init_config_policy.accounts[1].pubkey,
        expected_config_policy
    );
    assert_eq!(
        init_config_policy.data[0],
        AuctionInstruction::InitConfigPolicyV2 as u8
    );
    assert_eq!(
        init_config_policy.data.len(),
        1 + std::mem::size_of::<InitConfigPolicyV2Args>()
    );

    let set_config_policy = set_config_policy_v2_flags(
        forced_program_id,
        authority,
        ConfigPolicyV2Flags::from_flag(ConfigPolicyV2Flag::AllowServiceCommitOverride),
    );
    assert_eq!(set_config_policy.program_id, forced_program_id);
    assert_eq!(set_config_policy.accounts[1].pubkey, expected_config_policy);
    assert_eq!(
        set_config_policy.data[0],
        AuctionInstruction::SetConfigPolicyV2 as u8
    );

    let commit = commit_auction_settlement_v2(
        forced_program_id,
        authority,
        bundle_escrow,
        winner_vote_account,
        [1; 32],
        winner_node,
        17,
    );
    assert_eq!(commit.program_id, forced_program_id);
    assert_eq!(commit.accounts[2].pubkey, expected_config_policy);

    let post = post_bundle_result_v2(
        forced_program_id,
        authority,
        bundle_escrow,
        verifier_page,
        [2; 32],
        19,
        3,
        &[sample_page_entry()],
    );
    assert_eq!(post.program_id, forced_program_id);
    assert_eq!(post.accounts[2].pubkey, expected_config_policy);

    let legacy_post =
        post_bundle_result_v2_legacy(forced_program_id, authority, bundle_escrow, [3; 32], 23);
    assert_eq!(legacy_post.program_id, forced_program_id);
    assert_eq!(legacy_post.accounts[2].pubkey, expected_config_policy);

    let finalize = finalize_bundle_verification_v2(
        forced_program_id,
        authority,
        bundle_escrow,
        winner_node,
        refund_recipient,
        [4; 32],
        29,
        17,
        VerificationVerdictV2::Verified,
        0b011,
        &[verifier_page],
    );
    assert_eq!(finalize.program_id, forced_program_id);
    assert_eq!(finalize.accounts[5].pubkey, expected_config_policy);

    let remaining = [
        AccountMeta::new_readonly(Pubkey::new_unique(), false),
        AccountMeta::new(Pubkey::new_unique(), false),
    ];
    let finalize_with_remaining = finalize_bundle_verification_v2_with_remaining_accounts(
        forced_program_id,
        authority,
        bundle_escrow,
        winner_node,
        refund_recipient,
        [4; 32],
        29,
        17,
        VerificationVerdictV2::Verified,
        0b011,
        &remaining,
    );
    assert_eq!(&finalize_with_remaining.accounts[6..], &remaining);

    let claim_winner = claim_winner_lstake_v2(
        forced_program_id,
        bundle_escrow,
        winner_vote_account,
        vote_authority,
    );
    assert_eq!(claim_winner.program_id, forced_program_id);
    assert_eq!(claim_winner.accounts[4].pubkey, expected_config_policy);

    let claim_verifier = claim_verifier_lstake_v2(
        forced_program_id,
        bundle_escrow,
        verifier_vote_account,
        vote_authority,
        &[verifier_page],
    );
    assert_eq!(claim_verifier.program_id, forced_program_id);
    assert_eq!(claim_verifier.accounts[4].pubkey, expected_config_policy);

    let expire = expire_bundle_escrow_v2(forced_program_id, bundle_escrow, refund_recipient);
    assert_eq!(expire.program_id, forced_program_id);
    assert_eq!(expire.accounts[2].pubkey, expected_config_policy);
}

#[test]
fn set_config_policy_helpers_preserve_v2_and_small_v3_encodings() {
    let program_id = Pubkey::new_unique();
    let authority = Pubkey::new_unique();
    let replacement_authority = Pubkey::new_unique();
    let expected_config_policy = find_config_policy_for_program(program_id);
    let tier_config = RequestTierConfigV2::from_request_tier(RequestTier::Small);
    let small_settings = set_config_policy_v2_small_credit_settings(
        program_id,
        authority,
        true,
        replacement_authority,
    );
    let slash_authority = set_config_policy_v2_small_credit_slash_authority(
        program_id,
        authority,
        replacement_authority,
    );

    let instructions = [
        (
            set_config_policy_v2_flags(
                program_id,
                authority,
                ConfigPolicyV2Flags::from_flag(ConfigPolicyV2Flag::AllowServiceCommitOverride),
            ),
            193,
        ),
        (
            set_config_policy_v2_admin_authority(program_id, authority, 0, replacement_authority),
            193,
        ),
        (
            set_config_policy_v2_service_authority(program_id, authority, 0, replacement_authority),
            193,
        ),
        (
            set_config_policy_v2_verifier_settings(program_id, authority, 2, 1),
            193,
        ),
        (
            set_config_policy_v2_tier_config(
                program_id,
                authority,
                RequestTier::Small,
                tier_config,
            ),
            193,
        ),
        (
            set_config_policy_v2_max_auction_credits_per_update(program_id, authority, 10),
            193,
        ),
        (slash_authority.clone(), 161),
        (small_settings.clone(), 161),
    ];

    for (instruction, expected_len) in instructions {
        assert_eq!(instruction.program_id, program_id);
        assert_eq!(
            instruction.data[0],
            AuctionInstruction::SetConfigPolicyV2 as u8
        );
        assert_eq!(instruction.data.len(), expected_len);
        assert_eq!(instruction.accounts[0].pubkey, authority);
        assert!(instruction.accounts[0].is_signer);
        assert_eq!(instruction.accounts[1].pubkey, expected_config_policy);
    }

    let args = SetConfigPolicySmallV3Args::try_from(&small_settings.data[1..]).unwrap();
    assert_eq!(
        args.patch_kind,
        ConfigPolicyV2PatchKind::SMALL_CREDIT_SETTINGS
    );
    assert_eq!(args.small_credit_enabled, 1);
    assert_eq!(
        Pubkey::new_from_array(args.authority.inner()),
        replacement_authority
    );

    let args = SetConfigPolicySmallV3Args::try_from(&slash_authority.data[1..]).unwrap();
    assert_eq!(
        args.patch_kind,
        ConfigPolicyV2PatchKind::SMALL_CREDIT_SLASH_AUTHORITY
    );
    assert_eq!(
        Pubkey::new_from_array(args.authority.inner()),
        replacement_authority
    );
}

#[test]
fn slash_small_credits_uses_fixed_accounts_and_exact_payload() {
    let program_id = Pubkey::new_unique();
    let authority = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let token_account = Pubkey::new_unique();
    let token_program = Pubkey::new_unique();
    let instruction = slash_small_credits(
        program_id,
        authority,
        mint,
        token_account,
        token_program,
        2,
        5,
    );

    assert_eq!(instruction.program_id, program_id);
    assert_eq!(
        instruction.accounts,
        vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(find_config_policy_for_program(program_id), false),
            AccountMeta::new(mint, false),
            AccountMeta::new(token_account, false),
            AccountMeta::new_readonly(token_program, false),
        ]
    );
    assert_eq!(
        instruction.data.len(),
        1 + std::mem::size_of::<SlashSmallCreditsArgs>()
    );
    assert_eq!(
        instruction.data[0],
        AuctionInstruction::SlashSmallCredits as u8
    );
    assert_eq!(
        SlashSmallCreditsArgs::try_from(&instruction.data[1..]).unwrap(),
        SlashSmallCreditsArgs {
            amount: 2,
            sequence: 5,
        }
    );
}

#[test]
#[allow(deprecated)]
fn packed_signatures_verify_with_the_ed25519_precompile() {
    use solana_sdk::{signature::Keypair, signer::Signer};
    let signers = [Keypair::new(), Keypair::new()];
    let messages = [
        vec![42; 232],
        ambient_auction_api::BundleDisputeEvidenceV4Message::new(
            [1; 32],
            33,
            109,
            2,
            [2; 32],
            [[3; 32], [4; 32], [0; 32]],
        )
        .to_bytes(),
    ];
    for message in messages {
        let signatures = signers
            .each_ref()
            .map(|signer| (signer.pubkey(), signer.sign_message(&message)));
        let features = solana_sdk::feature_set::FeatureSet::all_enabled();
        for count in 1..=2 {
            let instruction = packed_ed25519_instruction(&signatures[..count], &message).unwrap();
            assert!(solana_ed25519_program::verify(&instruction.data, &[], &features).is_ok());
            let mut wrong_message = instruction.data.clone();
            *wrong_message.last_mut().unwrap() ^= 1;
            assert!(solana_ed25519_program::verify(&wrong_message, &[], &features).is_err());
            let mut wrong_signature = instruction.data;
            wrong_signature[2 + count * 14 + 32] ^= 1;
            assert!(solana_ed25519_program::verify(&wrong_signature, &[], &features).is_err());
        }
        assert!(packed_ed25519_instruction(&[signatures[0], signatures[0]], &message).is_err());
        assert!(packed_ed25519_instruction(&[], &message).is_err());
    }
}

#[test]
fn three_page_signed_dispute_fits_with_both_compute_budget_instructions() {
    use solana_sdk::{
        compute_budget::ComputeBudgetInstruction, message::Message, signature::Keypair,
        signer::Signer, transaction::Transaction,
    };
    let payer = Keypair::new();
    let first = Keypair::new();
    let second = Keypair::new();
    let message = [42; 232];
    let verify = packed_ed25519_instruction(
        &[
            (first.pubkey(), first.sign_message(&message)),
            (second.pubkey(), second.sign_message(&message)),
        ],
        &message,
    )
    .unwrap();
    for (page_count, expected_size) in [(3, 1231), (4, 1297)] {
        let pages: Vec<_> = (0..page_count)
            .map(|_| (Pubkey::new_unique(), Pubkey::new_unique()))
            .collect();
        let finalize = finalize_disputed_bundle_verification_v2(
            crate::ID,
            payer.pubkey(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            [7; 32],
            10,
            50,
            VerificationVerdictV2::Verified,
            0b011,
            &pages,
        );
        let tx = Transaction::new_unsigned(Message::new(
            &[
                ComputeBudgetInstruction::set_compute_unit_limit(400_000),
                ComputeBudgetInstruction::set_compute_unit_price(1),
                verify.clone(),
                finalize,
            ],
            Some(&payer.pubkey()),
        ));
        let size = bincode::serialize(&tx).unwrap().len();
        assert_eq!(size, expected_size);
        assert_eq!(
            size <= solana_sdk::packet::PACKET_DATA_SIZE,
            page_count == 3
        );
    }
}

#[test]
fn small_v4_claim_uses_only_fixed_unsigned_accounts() {
    let program = Pubkey::new_unique();
    let escrow = Pubkey::new_unique();
    let winner = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let instruction = claim_small_credits_v4(program, escrow, winner, mint);
    let token_program = solana_sdk::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
    let ata = Pubkey::find_program_address(
        &[winner.as_ref(), token_program.as_ref(), mint.as_ref()],
        &solana_sdk::pubkey!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"),
    )
    .0;
    assert_eq!(instruction.program_id, program);
    assert_eq!(instruction.data, [29]);
    assert_eq!(
        instruction.accounts,
        [
            AccountMeta::new(escrow, false),
            AccountMeta::new_readonly(find_config_policy_v2(program), false),
            AccountMeta::new(mint, false),
            AccountMeta::new(ata, false),
            AccountMeta::new_readonly(token_program, false),
        ]
    );
}

#[test]
fn replay_anchor_builder_uses_the_engine_pda_and_exact_access() {
    let program = Pubkey::new_unique();
    let miner = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let engine = [4; 32];
    let instruction = anchor_replay_spans_v1(program, miner, payer, engine, 17, [9; 32]);
    let anchor = Pubkey::find_program_address(
        &[
            ambient_auction_api::REPLAY_ANCHOR_V1_SEED,
            miner.as_ref(),
            engine.as_ref(),
        ],
        &program,
    )
    .0;
    assert_eq!(anchor, find_replay_anchor_v1(program, miner, engine));
    assert_ne!(anchor, find_replay_anchor_v1(program, miner, [5; 32]));
    assert_eq!(instruction.program_id, program);
    assert_eq!(
        instruction.accounts,
        [
            AccountMeta::new_readonly(miner, true),
            AccountMeta::new(payer, true),
            AccountMeta::new(anchor, false),
            AccountMeta::new_readonly(
                Pubkey::new_from_array(solana_system_interface::program::ID.to_bytes()),
                false
            ),
        ]
    );
    assert_eq!(
        instruction.data[0],
        AuctionInstruction::AnchorReplaySpansV1 as u8
    );
    let args =
        ambient_auction_api::AnchorReplaySpansV1Args::try_from(&instruction.data[1..]).unwrap();
    assert_eq!(args.engine, engine);
    assert_eq!(args.span_id, 17);
    assert_eq!(args.commit_sha256, [9; 32]);
}

#[test]
fn replay_settings_builder_sends_the_104_byte_payload() {
    let program = Pubkey::new_unique();
    let admin = Pubkey::new_unique();
    let replay = ambient_auction_api::ReplayPolicyV1 {
        class_id: [3; 32],
        version: ambient_auction_api::REPLAY_POLICY_V1_VERSION,
        tier_mask: ambient_auction_api::tier_bit(RequestTier::Large),
        arbiters: 3,
        hold_slots: 9_000,
        ..Default::default()
    };
    let instruction = set_config_policy_v2_replay_settings(program, admin, replay);
    assert_eq!(instruction.data.len(), 1 + 104);
    assert_eq!(
        instruction.data[0],
        AuctionInstruction::SetConfigPolicyV2 as u8
    );
    let args =
        ambient_auction_api::SetConfigPolicyReplayV1Args::try_from(&instruction.data[1..]).unwrap();
    assert_eq!(args.patch_kind, ConfigPolicyV2PatchKind::REPLAY_SETTINGS);
    assert_eq!(args.replay, replay);
    assert_eq!(
        instruction.accounts,
        [
            AccountMeta::new(admin, true),
            AccountMeta::new(find_config_policy_v2(program), false),
        ]
    );
}

#[test]
fn small_v4_builders_store_the_winner_only_at_open() {
    let program = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let winner = Pubkey::new_unique();
    let (open, keys) = super::open_small_bundle_escrow_v4_plan(
        program, payer, 7, [8; 32], payer, payer, 100, 200, 1, winner,
    );
    assert_eq!(
        open,
        super::open_small_bundle_escrow_v4(
            program, payer, 7, [8; 32], payer, payer, 100, 200, 1, winner,
        )
    );
    let args = ambient_auction_api::OpenSmallBundleEscrowV4Args::try_from(&open.data[1..]).unwrap();
    assert_eq!(args.winner_node_pubkey, winner.to_bytes());
    assert_eq!(open.data[0], 34);
    assert_eq!(
        keys.bundle_escrow,
        super::find_bundle_escrow_v2(program, payer, [8; 32], 7)
    );
    assert_eq!(open.accounts.len(), 4);
    assert!(!open.accounts[2].is_writable);
    let commit =
        super::commit_small_auction_settlement_v4(program, payer, keys.bundle_escrow, [9; 32]);
    assert_eq!(commit.data, [vec![35], vec![9; 32]].concat());
    assert_eq!(
        commit.accounts,
        vec![
            solana_sdk::instruction::AccountMeta::new_readonly(payer, true),
            solana_sdk::instruction::AccountMeta::new(keys.bundle_escrow, false),
            solana_sdk::instruction::AccountMeta::new_readonly(keys.config_policy, false),
        ]
    );
}
