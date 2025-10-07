
use alloy_primitives::{Address,U256};
use substreams::Hex;
use substreams_database_change::{pb::database::DatabaseChanges, tables::Tables};
use substreams_ethereum::pb::eth::v2::Block;
use substreams::errors::Error;
use substreams::store::{StoreGet, StoreGetString, StoreNew, StoreSet, StoreSetString};


// import the protobuf type
mod aerodrome {
    include!(concat!(env!("OUT_DIR"), "/aerodrome.rs"));
}

use aerodrome::{PoolCreatedEvents, PoolCreatedEvent, PoolEvents, MintEvent, BurnEvent, SwapEvent, FeesEvent, SetCustomFeeEvent};

mod abi;
use abi::factory::events::{PoolCreated, SetCustomFee};
use abi::AERODROME_POOL_FACTORY;

#[cfg(not(target_arch = "wasm32"))]
pub mod pool_calculator_impl;



/// filter poolCreated
#[substreams::handlers::map]
pub fn map_pool_created(block: Block) -> Result<PoolCreatedEvents, Error> {

    substreams::log::info!("🔍 =============== BLOCK INFO ===============");
    substreams::log::info!("📊 Block Number: {}", block.number);
    substreams::log::info!("🏷️  Block Hash: 0x{}", hex::encode(&block.hash));
    if let Some(header) = &block.header {
        substreams::log::info!("👨‍💼 Parent Hash: 0x{}", hex::encode(&header.parent_hash));
        if let Some(timestamp) = &header.timestamp {
            substreams::log::info!("⏰ Timestamp: {}", timestamp.seconds);
        }
    }
    

    let pools: Vec<_> = block
        .events::<PoolCreated>(&[&AERODROME_POOL_FACTORY])
        .filter_map(|(event, _log)| {
            substreams::log::info!("🎉 Found PoolCreated event: pool addr {}", Hex(&event.pool));
            
            let token0_address = format!("0x{}", Hex(&event.token0).to_string());
            let token1_address = format!("0x{}", Hex(&event.token1).to_string());
            let pool_address = format!("0x{}", Hex(&event.pool).to_string());

            Some(PoolCreatedEvent {
                token0: token0_address,
                token1: token1_address,
                stable: event.stable,
                pool: pool_address,
                pool_index: event.pool_index.to_string()
            })
        })
        .collect();


    Ok(PoolCreatedEvents { events: pools })
}

/// store the create pool address to filter for the following events
#[substreams::handlers::store]
pub fn store_pool_addresses(pool_created_events: PoolCreatedEvents, output: StoreSetString) {
    for pool_event in pool_created_events.events {
        // 1 only declare the existance of the pool
        output.set(0, &pool_event.pool, &"1".to_string());

        substreams::log::info!(
            "🏦 Stored pool address in store: {} (token0: {}, token1: {}, stable: {})",
            &pool_event.pool,
            &pool_event.token0,
            &pool_event.token1,
            pool_event.stable
        );
    }
}


/// filter for the events
#[substreams::handlers::map]
pub fn map_pool_events(
    block: Block,
    pools_created: PoolCreatedEvents, 
    pool_store: StoreGetString,       
) -> Result<PoolEvents, Error> {

    substreams::log::info!("🔍 Processing block {}, looking for Mint/Burn/Swap events using pool store", block.number);

    substreams::log::info!("🗄️ Store received for block processing");

    substreams::log::info!("📋 Current block pools_created count: {}", pools_created.events.len());
   
    let mut mint_events = Vec::new();
    let mut burn_events = Vec::new();
    let mut swap_events = Vec::new();
    let mut fees_events = Vec::new();
    let mut custom_fee_events = Vec::new();

    // 处理 SetCustomFee 事件（在 AERODROME_POOL_FACTORY 上）
    let factory_custom_fees: Vec<_> = block
        .events::<SetCustomFee>(&[&AERODROME_POOL_FACTORY])
        .filter_map(|(event, log)| {
            substreams::log::info!("🎉 Found SetCustomFee event: pool {} fee {}", Hex(&event.pool), event.fee);

            let pool_address = format!("0x{}", Hex(&event.pool).to_string()).to_lowercase();

            Some(SetCustomFeeEvent {
                pool: pool_address,
                fee: event.fee.to_string(),
                hash: format!("{}_{}",hex::encode(&log.receipt.transaction.hash), log.log.index)
            })
        })
        .collect();

    custom_fee_events.extend(factory_custom_fees);

    for transaction in block.transaction_traces.iter() {
        if let Some(transaction_data) = &transaction.receipt {
            for log in transaction_data.logs.iter() {

                let log_pool_address = Address::from_slice(&log.address).to_string().to_lowercase();
                let pool_exists = pool_store.get_last(&log_pool_address).is_some();

                if !pool_exists {
                    continue; //not the address of aerodrome v1
                } else {
                    substreams::log::info!("✅ Address FOUND in store: {} - Processing events...", &log_pool_address);
                }


                if log.topics.len() == 2 && format!("{}",hex::encode(&log.topics[0])) == "4c209b5fc8ad50758f13e2e1088ba56a560dff690a1c6fef26394f4c03821c4f".to_string() {
                    
                    let amount0 = U256::from_be_slice(&log.data[0..32]).to_string();
                    let amount1 = U256::from_be_slice(&log.data[32..64]).to_string();
                    substreams::log::info!("amouint0 = {}",&amount0);
                    substreams::log::info!("amouint1 = {:#?}",&amount1);
                    mint_events.push(MintEvent{
                        pool: log_pool_address.clone(),
                        // Address::from_slice standard ethereum address，with 0x and cap
                        sender: format!("{}",Address::from_slice(&log.topics[1][12..]).to_string().to_lowercase()),
                        amount0: U256::from_be_slice(&log.data[0..32]).to_string(),
                        amount1: U256::from_be_slice(&log.data[32..64]).to_string(),
                        hash:format!("{}_{}",hex::encode(&transaction.hash),&log.index)
                    });
                } else if log.topics.len() == 2 && format!("{}",hex::encode(&log.topics[0])) == "112c256902bf554b6ed882d2936687aaeb4225e8cd5b51303c90ca6cf43a8602".to_string() {
                    // Fees event
                    let amount0 = U256::from_be_slice(&log.data[0..32]).to_string();
                    let amount1 = U256::from_be_slice(&log.data[32..64]).to_string();
                    substreams::log::info!("Fees event - amount0: {}, amount1: {}", &amount0, &amount1);
                    fees_events.push(FeesEvent{
                        pool: log_pool_address.clone(),
                        sender: format!("{}",Address::from_slice(&log.topics[1][12..]).to_string().to_lowercase()),
                        amount0: amount0,
                        amount1: amount1,
                        hash:format!("{}_{}",hex::encode(&transaction.hash),&log.index)
                    });
                } else if log.topics.len() == 3 {
                    if format!("{}",hex::encode(&log.topics[0])) == "5d624aa9c148153ab3446c1b154f660ee7701e549fe9b62dab7171b1c80e6fa2" {
                        burn_events.push(BurnEvent{
                            pool: log_pool_address.clone(),
                            sender:format!("{}",Address::from_slice(&log.topics[1][12..]).to_string().to_lowercase()),
                            to: format!("{}",Address::from_slice(&log.topics[2][12..]).to_string().to_lowercase()),     // target address
                            amount0: U256::from_be_slice(&log.data[0..32]).to_string(),  // value
                            amount1: U256::from_be_slice(&log.data[32..64]).to_string(), // index
                            hash:format!("{}_{}",hex::encode(&transaction.hash),&log.index)
                        });
                    } else if format!("{}",hex::encode(&log.topics[0])) == "b3e2773606abfd36b5bd91394b3a54d1398336c65005baf7bf7a05efeffaf75b".to_string() {
                        swap_events.push(SwapEvent{
                            pool: log_pool_address.clone(),
                            sender:format!("{}",Address::from_slice(&log.topics[1][12..]).to_string().to_lowercase()),
                            to:format!("{}",Address::from_slice(&log.topics[2][12..]).to_string().to_lowercase()),
                            amount0_in:U256::from_be_slice(&log.data[0..32]).to_string(),
                            amount1_in:U256::from_be_slice(&log.data[32..64]).to_string(),
                            amount0_out:U256::from_be_slice(&log.data[64..96]).to_string(),
                            amount1_out:U256::from_be_slice(&log.data[96..128]).to_string(),
                            hash:format!("{}_{}",hex::encode(&transaction.hash),&log.index)
                        });
                    }
                }
            }
        }
    }


    substreams::log::info!(
        "📊 Block {} summary - Events extracted using store filter - Mint: {}, Burn: {}, Swap: {}, Fees: {}, CustomFees: {}",
        block.number,
        mint_events.len(),
        burn_events.len(),
        swap_events.len(),
        fees_events.len(),
        custom_fee_events.len()
    );

    Ok(PoolEvents {
        pool_created: pools_created.events,
        mints: mint_events,
        burns: burn_events,
        swaps: swap_events,
        fees: fees_events,
        custom_fees: custom_fee_events,
    })
}


#[substreams::handlers::map]
pub fn db_out(pool_events: PoolEvents) -> Result<DatabaseChanges, Error> {
    let mut tables = Tables::new();

    for event in pool_events.pool_created {
        tables
            .create_row("pool_created_events", &event.pool_index)
            .set("token0", &event.token0)
            .set("token1", &event.token1)
            .set("stable", event.stable)
            .set("pool", &event.pool)
            .set("pool_index", &event.pool_index);
    }

    for event in pool_events.mints {
        let amount0_decimal = to_decimal(&event.amount0).unwrap_or(event.amount0.clone());
        let amount1_decimal = to_decimal(&event.amount1).unwrap_or(event.amount1.clone());

        tables
            .create_row("mint_events", &event.hash)
            .set("pool", &event.pool)
            .set("sender", &event.sender)
            .set("amount0", &amount0_decimal)
            .set("amount1", &amount1_decimal);

        
    }

    for event in pool_events.burns {
        let amount0_decimal = to_decimal(&event.amount0).unwrap_or(event.amount0.clone());
        let amount1_decimal = to_decimal(&event.amount1).unwrap_or(event.amount1.clone());

        tables
            .create_row("burn_events", &event.hash)
            .set("pool", &event.pool)
            .set("sender", &event.sender)
            .set("to_address", &event.to)
            .set("amount0", &amount0_decimal)
            .set("amount1", &amount1_decimal);
    }

    for event in pool_events.swaps {
        let amount0_in_decimal = to_decimal(&event.amount0_in).unwrap_or(event.amount0_in.clone());
        let amount1_in_decimal = to_decimal(&event.amount1_in).unwrap_or(event.amount1_in.clone());
        let amount0_out_decimal = to_decimal(&event.amount0_out).unwrap_or(event.amount0_out.clone());
        let amount1_out_decimal = to_decimal(&event.amount1_out).unwrap_or(event.amount1_out.clone());

        tables
            .create_row("swap_events", &event.hash)
            .set("pool", &event.pool)
            .set("sender", &event.sender)
            .set("to_address", &event.to)
            .set("amount0_in", &amount0_in_decimal)
            .set("amount1_in", &amount1_in_decimal)
            .set("amount0_out", &amount0_out_decimal)
            .set("amount1_out", &amount1_out_decimal);
    }

    for event in pool_events.fees {
        let amount0_decimal = to_decimal(&event.amount0).unwrap_or(event.amount0.clone());
        let amount1_decimal = to_decimal(&event.amount1).unwrap_or(event.amount1.clone());

        tables
            .create_row("fees_events", &event.hash)
            .set("pool", &event.pool)
            .set("sender", &event.sender)
            .set("amount0", &amount0_decimal)
            .set("amount1", &amount1_decimal);
    }

    for event in pool_events.custom_fees {
        tables
            .create_row("custom_fee_events", &event.hash)
            .set("pool", &event.pool)
            .set("fee", &event.fee);
    }

    Ok(tables.to_database_changes())
}


fn to_decimal(hex_str: &str) -> Result<String, std::num::ParseIntError> {
    let hex_clean = hex_str.trim_start_matches("0x");
    let value = u128::from_str_radix(hex_clean, 10)?;
    Ok(value.to_string())
}

fn hex_to_u128(hex_str: &str) -> Result<u128, std::num::ParseIntError> {
    let hex_clean = hex_str.trim_start_matches("0x");
    u128::from_str_radix(hex_clean, 16)
}