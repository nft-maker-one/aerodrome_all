// Aerodrome ABI 定义模块 - 使用 alloy 替代 ethabi
// 基于确切的事件定义，参考 Uniswap v3 的高效过滤机制
use substreams_ethereum::Event;
use alloy_primitives::{Address, U256};

pub mod factory {
    use super::*;

    pub mod events {
        use super::*;

        #[derive(Debug, Clone, PartialEq)]
        pub struct PoolCreated {
            pub token0: Address,
            pub token1: Address,
            pub stable: bool,
            pub pool: Address,
            pub pool_index: U256,
        }

        #[derive(Debug, Clone, PartialEq)]
        pub struct SetCustomFee {
            pub pool: Address,
            pub fee: U256,
        }

        impl Event for PoolCreated {
            const NAME: &'static str = "PoolCreated";
            fn match_log(log: &substreams_ethereum::pb::eth::v2::Log) -> bool {
                // PoolCreated(address indexed token0, address indexed token1, bool indexed stable, address pool, uint256)
                if log.topics.len() != 4 { return false; }

                // 事件签名将由 substreams-ethereum 自动计算
                true
            }

            fn decode(log: &substreams_ethereum::pb::eth::v2::Log) -> Result<Self, String> {
                if log.topics.len() != 4 || log.data.len() < 64 {
                    return Err("Invalid log format for PoolCreated".to_string());
                }

                // 解析 indexed 参数
                let token0 = Address::from_slice(&log.topics[1][12..]);
                let token1 = Address::from_slice(&log.topics[2][12..]);
                let stable = log.topics[3][31] != 0;

                // 解析 data 中的非 indexed 参数
                let pool = Address::from_slice(&log.data[12..32]);
                let pool_index = U256::from_be_slice(&log.data[32..64]);

                Ok(PoolCreated {
                    token0,
                    token1,
                    stable,
                    pool,
                    pool_index,
                })
            }
        }

        impl Event for SetCustomFee {
            const NAME: &'static str = "SetCustomFee";
            fn match_log(log: &substreams_ethereum::pb::eth::v2::Log) -> bool {
                // SetCustomFee(address indexed pool, uint256 fee)
                if log.topics.len() != 2 { return false; }
                if log.data.len() != 32 { return false; }
                true
            }

            fn decode(log: &substreams_ethereum::pb::eth::v2::Log) -> Result<Self, String> {
                if log.topics.len() != 2 || log.data.len() != 32 {
                    return Err("Invalid log format for SetCustomFee".to_string());
                }

                // 解析 indexed 参数
                let pool = Address::from_slice(&log.topics[1][12..]);

                // 解析 data 中的非 indexed 参数
                let fee = U256::from_be_slice(&log.data[0..32]);

                Ok(SetCustomFee {
                    pool,
                    fee,
                })
            }
        }
    }
}

pub mod pool {
    use super::*;

    pub mod events {
        use super::*;

        #[derive(Debug, Clone, PartialEq)]
        pub struct Mint {
            pub sender: Address,
            pub amount0: U256,
            pub amount1: U256,
        }

        impl Event for Mint {
            const NAME: &'static str = "Mint";
            fn match_log(log: &substreams_ethereum::pb::eth::v2::Log) -> bool {
                // Mint(address indexed sender, uint256 amount0, uint256 amount1)
                if log.topics.len() != 2 { return false; }
                if log.data.len() != 64 { return false; }
                // 让 substreams-ethereum 自动处理 topic 匹配
                true
            }

            fn decode(log: &substreams_ethereum::pb::eth::v2::Log) -> Result<Self, String> {
                if log.topics.len() != 2 || log.data.len() != 64 {
                    return Err("Invalid log format for Mint".to_string());
                }

                let sender = Address::from_slice(&log.topics[1][12..]);
                let amount0 = U256::from_be_slice(&log.data[0..32]);
                let amount1 = U256::from_be_slice(&log.data[32..64]);

                Ok(Mint {
                    sender,
                    amount0,
                    amount1,
                })
            }
        }

        #[derive(Debug, Clone, PartialEq)]
        pub struct Burn {
            pub from: Address,
            pub target: Address,
            pub value: U256,
            pub index: U256,
        }

        impl Event for Burn {
            const NAME: &'static str = "Burn";
            fn match_log(log: &substreams_ethereum::pb::eth::v2::Log) -> bool {
                // Burn(address indexed from, address indexed target, uint256 value, uint256 index)
                if log.topics.len() != 3 { return false; }
                if log.data.len() != 64 { return false; }
                // 让 substreams-ethereum 自动处理 topic 匹配
                true
            }

            fn decode(log: &substreams_ethereum::pb::eth::v2::Log) -> Result<Self, String> {
                if log.topics.len() != 3 || log.data.len() != 64 {
                    return Err("Invalid log format for Burn".to_string());
                }

                let from = Address::from_slice(&log.topics[1][12..]);
                let target = Address::from_slice(&log.topics[2][12..]);
                let value = U256::from_be_slice(&log.data[0..32]);
                let index = U256::from_be_slice(&log.data[32..64]);

                Ok(Burn {
                    from,
                    target,
                    value,
                    index,
                })
            }
        }

        #[derive(Debug, Clone, PartialEq)]
        pub struct Swap {
            pub sender: Address,
            pub amount0_in: U256,
            pub amount1_in: U256,
            pub amount0_out: U256,
            pub amount1_out: U256,
            pub to: Address,
        }

        impl Event for Swap {
            const NAME: &'static str = "Swap";
            fn match_log(log: &substreams_ethereum::pb::eth::v2::Log) -> bool {
                // Swap(address indexed sender, address indexed to, uint256 amount0In, uint256 amount1In, uint256 amount0Out, uint256 amount1Out)
                if log.topics.len() != 3 { return false; }
                if log.data.len() != 128 { return false; }
                // 让 substreams-ethereum 自动处理 topic 匹配
                true
            }

            fn decode(log: &substreams_ethereum::pb::eth::v2::Log) -> Result<Self, String> {
                if log.topics.len() != 3 || log.data.len() != 128 {
                    return Err("Invalid log format for Swap".to_string());
                }

                let sender = Address::from_slice(&log.topics[1][12..]);
                let to = Address::from_slice(&log.topics[2][12..]);
                let amount0_in = U256::from_be_slice(&log.data[0..32]);
                let amount1_in = U256::from_be_slice(&log.data[32..64]);
                let amount0_out = U256::from_be_slice(&log.data[64..96]);
                let amount1_out = U256::from_be_slice(&log.data[96..128]);

                Ok(Swap {
                    sender,
                    to,
                    amount0_in,
                    amount1_in,
                    amount0_out,
                    amount1_out,
                })
            }
        }
    }
}

// Aerodrome PoolFactory 合约地址 (Base 网络)
pub const AERODROME_POOL_FACTORY: [u8; 20] = [
    0x42, 0x0d, 0xd3, 0x81, 0xb3, 0x1a, 0xef, 0x66, 0x83, 0xdb,
    0x6b, 0x90, 0x20, 0x84, 0xcb, 0x0f, 0xfe, 0xce, 0x40, 0xda
];