use alloy::sol;
use alloy::{
    primitives::{Address, U256},
    providers::{ProviderBuilder, RootProvider},
    transports::http::{Client, Http},
};
use sqlx::{PgPool, Row};
use bigdecimal::BigDecimal;
use std::str::FromStr;
use std::sync::Arc;

sol!(
    #[sol(rpc)]
    contract IPool {
        function metadata() external view returns (uint256 dec0, uint256 dec1, uint256 r0, uint256 r1, bool st, address t0, address t1);
        function getAmountOut(uint256 amountIn, address tokenIn) external view returns (uint256);
    }
);

#[derive(Debug)]
pub enum PoolEvent {
    Mint {
        sender: String,
        amount0: BigDecimal,
        amount1: BigDecimal
    },
    Burn {
        sender: String,
        to_address: String,
        amount0: BigDecimal,
        amount1: BigDecimal,
    },
    Swap {
        sender: String,
        to_address: String,
        amount0_in: BigDecimal,
        amount1_in: BigDecimal,
        amount0_out: BigDecimal,
        amount1_out: BigDecimal,
    },
    Fees {
        sender: String,
        amount0: BigDecimal,  // token0 fees amount
        amount1: BigDecimal,  // token1 fees amount
    },
}

pub struct Pool {
    pub address: Address,
    pub reserve0: U256,
    pub reserve1: U256,
    pub token0: Address,
    pub token1: Address,
    pub decimal0: U256,
    pub decimal1: U256,
    pub stable: bool,
    pub fee: u32,
    pub db_pool: Option<PgPool>,
    pub provider: Option<Arc<RootProvider<Http<Client>>>>,
}

impl Pool {
    pub fn new(
        address: Address,
        token0: Address,
        token1: Address,
    ) -> Self {
        Self {
            address,
            reserve0: U256::ZERO,
            reserve1: U256::ZERO,
            token0,
            token1,
            decimal0: U256::from(10).pow(U256::from(18)), // default 18 decimals, it will not be used in volatile
            decimal1: U256::from(10).pow(U256::from(18)), // default 18 decimals
            stable: false,
            fee: 0, // will be set in update_info
            db_pool: None,
            provider: None,
        }
    }

    pub fn set_database(&mut self, db_pool: PgPool) {
        self.db_pool = Some(db_pool);
    }

    pub fn set_rpc_provider(&mut self, rpc_url: &str) -> Result<(), PoolError> {
        let provider = ProviderBuilder::new()
            .on_http(rpc_url.parse().map_err(|e| {
                PoolError::ProviderError(format!("Invalid RPC URL: {}", e))
            })?);
        self.provider = Some(Arc::new(provider));
        Ok(())
    }

    pub async fn update_info(&mut self) -> Result<(), PoolError> {
        if let Some(ref db_pool) = self.db_pool {
            let pool_address = format!("0x{:x}", self.address).to_lowercase();

            let pool_info = sqlx::query(
                "SELECT stable FROM pool_created_events WHERE LOWER(pool) = $1 LIMIT 1"
            )
            .bind(&pool_address)
            .fetch_optional(db_pool)
            .await
            .map_err(|e| PoolError::DatabaseError(format!("Failed to query pool info: {}", e)))?;

            if let Some(info) = pool_info {
                let stable: bool = info.get("stable");
                self.stable = stable;

                // Query SetCustomFee event for this pool
                let custom_fee_query = sqlx::query(
                    "SELECT fee FROM custom_fee_events WHERE LOWER(pool) = $1 ORDER BY created_at DESC LIMIT 1"
                )
                .bind(&pool_address)
                .fetch_optional(db_pool)
                .await
                .map_err(|e| PoolError::DatabaseError(format!("Failed to query custom fee: {}", e)))?;

                // Set fee based on SetCustomFee event or default values
                if let Some(custom_fee_row) = custom_fee_query {
                    let fee_str: String = custom_fee_row.get("fee");
                    self.fee = fee_str.parse::<u32>().unwrap_or_else(|_| {
                        // Default fee if parse fails
                        if self.stable { 5 } else { 30 }
                    });
                } else {
                    // Default fee if no SetCustomFee event found
                    self.fee = if self.stable { 5 } else { 30 };
                }

                // If stable pool, fetch decimal info from RPC
                if self.stable {
                    if let Some(ref provider) = self.provider {
                        let contract = IPool::new(self.address, provider.clone());

                        let result = contract.metadata().call().await.map_err(
                            |e| PoolError::ContractCallError(format!("Failed to call metadata: {}", e))
                        )?;

                        self.decimal0 = result.dec0;
                        self.decimal1 = result.dec1;
                    } else {
                        return Err(PoolError::ProviderError("RPC provider not set for stable pool".to_string()));
                    }
                }
            }

            // Calculate accumulated reserves from database
            let (r0_calculated, r1_calculated) = self.calculate_reserves_from_database(db_pool).await?;
            self.reserve0 = r0_calculated;
            self.reserve1 = r1_calculated;
        }

        Ok(())
    }

    /// calculate the accumlated reserve by the Mint,Burn,Swap and Fee events
    async fn calculate_reserves_from_database(&self, db_pool: &PgPool) -> Result<(U256, U256), PoolError> {
        let pool_address = format!("0x{:x}", self.address).to_lowercase();

        let events = self.get_pool_events_from_db(db_pool, &pool_address).await?;

        if events.is_empty() {
            return Ok((U256::ZERO, U256::ZERO));
        }

        let mut reserve0 = BigDecimal::from(0);
        let mut reserve1 = BigDecimal::from(0);

        for event in &events {
            match event {
                PoolEvent::Mint { amount0, amount1, .. } => {
                    reserve0 += amount0;
                    reserve1 += amount1;
                }
                PoolEvent::Burn { amount0, amount1, .. } => {
                    reserve0 -= amount0;
                    reserve1 -= amount1;
                }
                PoolEvent::Swap { amount0_in, amount1_in, amount0_out, amount1_out, .. } => {
                    reserve0 = &reserve0 + amount0_in - amount0_out;
                    reserve1 = &reserve1 + amount1_in - amount1_out;
                }
                PoolEvent::Fees { amount0, amount1, .. } => {
                    reserve0 -= amount0;
                    reserve1 -= amount1;
                }
            }

            if reserve0 < BigDecimal::from(0) {
                reserve0 = BigDecimal::from(0);
            }
            if reserve1 < BigDecimal::from(0) {
                reserve1 = BigDecimal::from(0);
            }
        }

        let r0_string = reserve0.to_string();
        let r0_str = r0_string.split('.').next().unwrap_or("0");
        let r1_string = reserve1.to_string();
        let r1_str = r1_string.split('.').next().unwrap_or("0");

        let r0_u256 = U256::from_str(r0_str).unwrap_or(U256::ZERO);
        let r1_u256 = U256::from_str(r1_str).unwrap_or(U256::ZERO);

        Ok((r0_u256, r1_u256))
    }

    async fn get_pool_events_from_db(&self, db_pool: &PgPool, pool_address: &str) -> Result<Vec<PoolEvent>, PoolError> {
        let mut events = Vec::new();

        let mint_rows = sqlx::query(
            "SELECT sender, amount0, amount1 FROM mint_events WHERE LOWER(pool) = $1 ORDER BY created_at ASC"
        )
        .bind(pool_address)
        .fetch_all(db_pool)
        .await
        .map_err(|e| PoolError::DatabaseError(format!("Database error: {}", e)))?;

        // Process Mint events
        for row in mint_rows {
            let amount0_str: String = row.get("amount0");
            let amount1_str: String = row.get("amount1");
            let amount0 = BigDecimal::from_str(&amount0_str).unwrap_or_else(|_| BigDecimal::from(0));
            let amount1 = BigDecimal::from_str(&amount1_str).unwrap_or_else(|_| BigDecimal::from(0));

            events.push(PoolEvent::Mint {
                sender: row.get("sender"),
                amount0,
                amount1,
            });
        }

        let burn_rows = sqlx::query(
            "SELECT sender, to_address, amount0, amount1 FROM burn_events WHERE LOWER(pool) = $1 ORDER BY created_at ASC"
        )
        .bind(pool_address)
        .fetch_all(db_pool)
        .await
        .map_err(|e| PoolError::DatabaseError(format!("Database error: {}", e)))?;

         // Process Burn events
        for row in burn_rows {
            let amount0_str: String = row.get("amount0");
            let amount1_str: String = row.get("amount1");
            let amount0 = BigDecimal::from_str(&amount0_str).unwrap_or_else(|_| BigDecimal::from(0));
            let amount1 = BigDecimal::from_str(&amount1_str).unwrap_or_else(|_| BigDecimal::from(0));

            events.push(PoolEvent::Burn {
                sender: row.get("sender"),
                to_address: row.get("to_address"),
                amount0,
                amount1,
            });
        }

        let swap_rows = sqlx::query(
            "SELECT sender, to_address, amount0_in, amount1_in, amount0_out, amount1_out
             FROM swap_events WHERE LOWER(pool) = $1 ORDER BY created_at ASC"
        )
        .bind(pool_address)
        .fetch_all(db_pool)
        .await
        .map_err(|e| PoolError::DatabaseError(format!("Database error: {}", e)))?;

        for row in swap_rows {
            let amount0_in_str: String = row.get("amount0_in");
            let amount1_in_str: String = row.get("amount1_in");
            let amount0_out_str: String = row.get("amount0_out");
            let amount1_out_str: String = row.get("amount1_out");

            let amount0_in = BigDecimal::from_str(&amount0_in_str).unwrap_or_else(|_| BigDecimal::from(0));
            let amount1_in = BigDecimal::from_str(&amount1_in_str).unwrap_or_else(|_| BigDecimal::from(0));
            let amount0_out = BigDecimal::from_str(&amount0_out_str).unwrap_or_else(|_| BigDecimal::from(0));
            let amount1_out = BigDecimal::from_str(&amount1_out_str).unwrap_or_else(|_| BigDecimal::from(0));

            //  Process Swap events
            events.push(PoolEvent::Swap {
                sender: row.get("sender"),
                to_address: row.get("to_address"),
                amount0_in,
                amount1_in,
                amount0_out,
                amount1_out,
            });
        }

        // Process Fees events
        let fees_rows = sqlx::query(
            "SELECT sender, amount0, amount1 FROM fees_events WHERE LOWER(pool) = $1 ORDER BY created_at ASC"
        )
        .bind(pool_address)
        .fetch_all(db_pool)
        .await
        .map_err(|e| PoolError::DatabaseError(format!("Database error: {}", e)))?;

        for row in fees_rows {
            let amount0_str: String = row.get("amount0");
            let amount1_str: String = row.get("amount1");
            let amount0 = BigDecimal::from_str(&amount0_str).unwrap_or_else(|_| BigDecimal::from(0));
            let amount1 = BigDecimal::from_str(&amount1_str).unwrap_or_else(|_| BigDecimal::from(0));

            events.push(PoolEvent::Fees {
                sender: row.get("sender"),
                amount0,
                amount1,
            });
        }

        Ok(events)
    }

    pub fn get_amount_out(&self, amount_in: U256, token_in: Address) -> Result<U256, PoolError> {
        if amount_in == U256::ZERO {
            return Err(PoolError::ArithmeticalError("Amount in cannot be zero".to_string()));
        }

        if token_in != self.token0 && token_in != self.token1 {
            return Err(PoolError::ArithmeticalError("Invalid token address".to_string()));
        }

        if self.reserve0 == U256::ZERO || self.reserve1 == U256::ZERO {
            return Err(PoolError::ArithmeticalError("Insufficient liquidity".to_string()));
        }

        // Use the custom fee or default fee
        let fee = U256::from(self.fee);

        let fee_amount = amount_in
            .checked_mul(fee)
            .ok_or_else(|| PoolError::ArithmeticalError("fee multiplication overflow".to_string()))?
            .checked_div(U256::from(10000))
            .ok_or_else(|| PoolError::ArithmeticalError("fee division overflow".to_string()))?;

        let amount_in_after_fee = amount_in.checked_sub(fee_amount).ok_or_else(|| {
            PoolError::ArithmeticalError("fee subtraction error".to_string())
        })?;

        if amount_in_after_fee == U256::ZERO {
            return Err(PoolError::ArithmeticalError("Amount too small after fee deduction".to_string()));
        }

        if self.stable {
            // Stable pool uses curve formula xy(x² + y²) with decimal normalization
            let xy = self._k(self.reserve0, self.reserve1)?;

            // Normalize inputs and reserves to 18 decimals
            let reserve0_normalized = self.reserve0
                .checked_mul(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("reserve0 normalization overflow".to_string()))?
                .checked_div(self.decimal0)
                .ok_or_else(|| PoolError::ArithmeticalError("reserve0 normalization division error".to_string()))?;

            let reserve1_normalized = self.reserve1
                .checked_mul(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("reserve1 normalization overflow".to_string()))?
                .checked_div(self.decimal1)
                .ok_or_else(|| PoolError::ArithmeticalError("reserve1 normalization division error".to_string()))?;

            let (reserve_a, reserve_b) = if token_in == self.token0 {
                (reserve0_normalized, reserve1_normalized)
            } else {
                (reserve1_normalized, reserve0_normalized)
            };

            let amount_in_normalized = if token_in == self.token0 {
                amount_in_after_fee
                    .checked_mul(U256::from(10).pow(U256::from(18)))
                    .ok_or_else(|| PoolError::ArithmeticalError("amount normalization overflow".to_string()))?
                    .checked_div(self.decimal0)
                    .ok_or_else(|| PoolError::ArithmeticalError("amount normalization division error".to_string()))?
            } else {
                amount_in_after_fee
                    .checked_mul(U256::from(10).pow(U256::from(18)))
                    .ok_or_else(|| PoolError::ArithmeticalError("amount normalization overflow".to_string()))?
                    .checked_div(self.decimal1)
                    .ok_or_else(|| PoolError::ArithmeticalError("amount normalization division error".to_string()))?
            };

            let new_reserve_a = reserve_a.checked_add(amount_in_normalized).ok_or_else(|| {
                PoolError::ArithmeticalError("reserve addition overflow".to_string())
            })?;

            let new_y = self._get_y(new_reserve_a, xy, reserve_b)?;
            let out_y = reserve_b.checked_sub(new_y).ok_or_else(|| {
                PoolError::ArithmeticalError("output calculation underflow".to_string())
            })?;

            // Determine output token decimals and denormalize
            let out_decimal = if token_in == self.token0 {
                self.decimal1
            } else {
                self.decimal0
            };

            out_y
                .checked_mul(out_decimal)
                .ok_or_else(|| PoolError::ArithmeticalError("output denormalization overflow".to_string()))?
                .checked_div(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("output denormalization division error".to_string()))
        } else {
            // Volatile pool uses standard AMM formula: (amount_in_after_fee * reserve_b) / (reserve_a + amount_in_after_fee)
            let (reserve_a, reserve_b) = if token_in == self.token0 {
                (self.reserve0, self.reserve1)
            } else {
                (self.reserve1, self.reserve0)
            };

            let numerator = amount_in_after_fee.checked_mul(reserve_b).ok_or_else(|| {
                PoolError::ArithmeticalError("amount mul reserve overflow".to_string())
            })?;

            let denominator = reserve_a.checked_add(amount_in_after_fee).ok_or_else(|| {
                PoolError::ArithmeticalError("reserve addition overflow".to_string())
            })?;

            numerator.checked_div(denominator).ok_or_else(|| {
                PoolError::ArithmeticalError("division error".to_string())
            })
        }
    }

    pub fn get_pool_info(&self) -> PoolInfo {
        PoolInfo {
            address: format!("0x{:x}", self.address),
            token0: format!("0x{:x}", self.token0),
            token1: format!("0x{:x}", self.token1),
            reserve0: self.reserve0,
            reserve1: self.reserve1,
            fee: U256::from(self.fee),
            stable: self.stable,
            liquidity: self.calculate_liquidity(self.reserve0, self.reserve1),
        }
    }

    /// Get current token price (token0 relative to token1)
    pub fn get_price(&self) -> f64 {
        if self.reserve0 == U256::ZERO {
            return 0.0;
        }
        let r0 = self.reserve0.to::<u128>() as f64;
        let r1 = self.reserve1.to::<u128>() as f64;
        r1 / r0
    }

    /// Batch calculate outputs for multiple inputs
    pub fn get_amounts_out(&self, amounts_in: Vec<U256>, token_in: Address) -> Vec<Result<U256, PoolError>> {
        amounts_in.into_iter()
            .map(|amount| self.get_amount_out(amount, token_in))
            .collect()
    }

    /// Calculate price impact
    pub fn calculate_price_impact(&self, amount_in: U256, token_in: Address) -> Result<f64, PoolError> {
        let price_before = self.get_price();
        let amount_out = self.get_amount_out(amount_in, token_in)?;

        // Simulate reserves after execution
        let (new_reserve0, new_reserve1) = if token_in == self.token0 {
            (
                self.reserve0.saturating_add(amount_in),
                self.reserve1.saturating_sub(amount_out)
            )
        } else {
            (
                self.reserve0.saturating_sub(amount_out),
                self.reserve1.saturating_add(amount_in)
            )
        };

        let price_after = if new_reserve0 == U256::ZERO {
            0.0
        } else {
            let r0 = new_reserve0.to::<u128>() as f64;
            let r1 = new_reserve1.to::<u128>() as f64;
            r1 / r0
        };

        let impact = if price_before == 0.0 {
            0.0
        } else {
            ((price_after - price_before) / price_before * 100.0).abs()
        };

        Ok(impact)
    }

    /// Get reverse input amount (given desired output)
    pub fn get_amount_in(&self, amount_out: U256, token_in: Address) -> Result<U256, PoolError> {
        if amount_out == U256::ZERO {
            return Err(PoolError::ArithmeticalError("Amount out cannot be zero".to_string()));
        }

        let (reserve_in, reserve_out) = if token_in == self.token0 {
            (self.reserve0, self.reserve1)
        } else {
            (self.reserve1, self.reserve0)
        };

        if amount_out >= reserve_out {
            return Err(PoolError::ArithmeticalError("Amount out exceeds reserve".to_string()));
        }

        let fee = U256::from(self.fee);
        let fee_multiplier = U256::from(10000).saturating_sub(fee);

        if self.stable {
            // Stable pool reverse calculation is more complex, using approximation method
            // This is a simplified version, practical applications may need more precise iterative algorithms
            let numerator = amount_out
                .checked_mul(reserve_in)
                .ok_or_else(|| PoolError::ArithmeticalError("Multiplication overflow".to_string()))?
                .checked_mul(U256::from(10000))
                .ok_or_else(|| PoolError::ArithmeticalError("Multiplication overflow".to_string()))?;

            let denominator = reserve_out
                .checked_sub(amount_out)
                .ok_or_else(|| PoolError::ArithmeticalError("Subtraction underflow".to_string()))?
                .checked_mul(fee_multiplier)
                .ok_or_else(|| PoolError::ArithmeticalError("Multiplication overflow".to_string()))?;

            numerator.checked_div(denominator)
                .ok_or_else(|| PoolError::ArithmeticalError("Division error".to_string()))
        } else {
            // Volatile pool exact formula
            let numerator = reserve_in
                .checked_mul(amount_out)
                .ok_or_else(|| PoolError::ArithmeticalError("Multiplication overflow".to_string()))?
                .checked_mul(U256::from(10000))
                .ok_or_else(|| PoolError::ArithmeticalError("Multiplication overflow".to_string()))?;

            let denominator = reserve_out
                .checked_sub(amount_out)
                .ok_or_else(|| PoolError::ArithmeticalError("Subtraction underflow".to_string()))?
                .checked_mul(fee_multiplier)
                .ok_or_else(|| PoolError::ArithmeticalError("Multiplication overflow".to_string()))?;

            numerator.checked_div(denominator)
                .ok_or_else(|| PoolError::ArithmeticalError("Division error".to_string()))
        }
    }

    fn calculate_liquidity(&self, reserve0: U256, reserve1: U256) -> U256 {
        if reserve0 == U256::ZERO || reserve1 == U256::ZERO {
            return U256::ZERO;
        }

        let product = reserve0.saturating_mul(reserve1);

        // Simple square root approximation
        let mut x = product;
        let mut y = (x + U256::from(1)) / U256::from(2);

        while y < x {
            x = y;
            y = (x + product / x) / U256::from(2);
        }

        x
    }

    /// Calculate stable pool invariant k = xy(x² + y²) with decimal normalization
    fn _k(&self, x: U256, y: U256) -> Result<U256, PoolError> {
        if self.stable {
            let _x = x
                .checked_mul(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("x normalization overflow".to_string()))?
                .checked_div(self.decimal0)
                .ok_or_else(|| PoolError::ArithmeticalError("x normalization division error".to_string()))?;

            let _y = y
                .checked_mul(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("y normalization overflow".to_string()))?
                .checked_div(self.decimal1)
                .ok_or_else(|| PoolError::ArithmeticalError("y normalization division error".to_string()))?;

            let _a = _x
                .checked_mul(_y)
                .ok_or_else(|| PoolError::ArithmeticalError("xy multiplication overflow".to_string()))?
                .checked_div(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("xy division error".to_string()))?;

            let x_squared = _x
                .checked_mul(_x)
                .ok_or_else(|| PoolError::ArithmeticalError("x squared overflow".to_string()))?
                .checked_div(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("x squared division error".to_string()))?;

            let y_squared = _y
                .checked_mul(_y)
                .ok_or_else(|| PoolError::ArithmeticalError("y squared overflow".to_string()))?
                .checked_div(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("y squared division error".to_string()))?;

            let _b = x_squared.checked_add(y_squared).ok_or_else(|| {
                PoolError::ArithmeticalError("squares addition overflow".to_string())
            })?;

            _a.checked_mul(_b)
                .ok_or_else(|| PoolError::ArithmeticalError("final multiplication overflow".to_string()))?
                .checked_div(U256::from(10).pow(U256::from(18)))
                .ok_or_else(|| PoolError::ArithmeticalError("final division error".to_string()))
        } else {
            x.checked_mul(y)
                .ok_or_else(|| PoolError::ArithmeticalError("volatile k multiplication overflow".to_string()))
        }
    }

    fn _f(&self, x0: U256, y: U256) -> Result<U256, PoolError> {
        let _a = x0
            .checked_mul(y)
            .ok_or_else(|| PoolError::ArithmeticalError("xy multiplication overflow in _f".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("xy division overflow in _f".to_string()))?;

        let x0_squared = x0
            .checked_mul(x0)
            .ok_or_else(|| PoolError::ArithmeticalError("x0 squared overflow in _f".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("x0 squared division overflow in _f".to_string()))?;

        let y_squared = y
            .checked_mul(y)
            .ok_or_else(|| PoolError::ArithmeticalError("y squared overflow in _f".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("y squared division overflow in _f".to_string()))?;

        let _b = x0_squared.checked_add(y_squared).ok_or_else(|| {
            PoolError::ArithmeticalError("squares addition overflow in _f".to_string())
        })?;

        _a.checked_mul(_b)
            .ok_or_else(|| PoolError::ArithmeticalError("final multiplication overflow in _f".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("final division overflow in _f".to_string()))
    }

    fn _d(&self, x0: U256, y: U256) -> Result<U256, PoolError> {
        let y_squared = y
            .checked_mul(y)
            .ok_or_else(|| PoolError::ArithmeticalError("y squared overflow in _d".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("y squared division overflow in _d".to_string()))?;

        let first_term = U256::from(3)
            .checked_mul(x0)
            .ok_or_else(|| PoolError::ArithmeticalError("3x0 multiplication overflow in _d".to_string()))?
            .checked_mul(y_squared)
            .ok_or_else(|| PoolError::ArithmeticalError("3x0y2 multiplication overflow in _d".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("first term division overflow in _d".to_string()))?;

        let x0_squared = x0
            .checked_mul(x0)
            .ok_or_else(|| PoolError::ArithmeticalError("x0 squared overflow in _d".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("x0 squared division overflow in _d".to_string()))?;

        let second_term = x0_squared
            .checked_mul(x0)
            .ok_or_else(|| PoolError::ArithmeticalError("x0^3 multiplication overflow in _d".to_string()))?
            .checked_div(U256::from(10).pow(U256::from(18)))
            .ok_or_else(|| PoolError::ArithmeticalError("second term division overflow in _d".to_string()))?;

        first_term.checked_add(second_term).ok_or_else(|| {
            PoolError::ArithmeticalError("final addition overflow in _d".to_string())
        })
    }

    fn _get_y(&self, x0: U256, xy: U256, mut y: U256) -> Result<U256, PoolError> {
        for _i in 0..255 {
            let k = self._f(x0, y)?;

            if k < xy {
                let numerator = xy
                    .checked_sub(k)
                    .ok_or_else(|| PoolError::ArithmeticalError("xy sub k underflow".to_string()))?
                    .checked_mul(U256::from(10).pow(U256::from(18)))
                    .ok_or_else(|| PoolError::ArithmeticalError("numerator multiplication overflow".to_string()))?;

                let denominator = self._d(x0, y)?;

                let mut dy = if denominator == U256::ZERO {
                    U256::ZERO
                } else {
                    numerator.checked_div(denominator).unwrap_or(U256::ZERO)
                };

                if dy == U256::ZERO {
                    if k == xy {
                        return Ok(y);
                    }
                    dy = U256::from(1);
                }
                y = y.checked_add(dy).unwrap_or(y);
            } else {
                let numerator = k
                    .checked_sub(xy)
                    .ok_or_else(|| PoolError::ArithmeticalError("k sub xy underflow".to_string()))?
                    .checked_mul(U256::from(10).pow(U256::from(18)))
                    .ok_or_else(|| PoolError::ArithmeticalError("numerator multiplication overflow".to_string()))?;

                let denominator = self._d(x0, y)?;

                let mut dy = if denominator == U256::ZERO {
                    U256::ZERO
                } else {
                    numerator.checked_div(denominator).unwrap_or(U256::ZERO)
                };

                if dy == U256::ZERO {
                    if k == xy {
                        return Ok(y);
                    }
                    dy = U256::from(1);
                }
                y = y.checked_sub(dy).unwrap_or(U256::ZERO);
            }
        }

        Err(PoolError::ArithmeticalError(
            "Newton's method failed to converge after 255 iterations".to_string()
        ))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PoolError {
    #[error("provider error: {0}")]
    ProviderError(String),
    #[error("contract call error: {0}")]
    ContractCallError(String),
    #[error("arithmetical error: {0}")]
    ArithmeticalError(String),
    #[error("database error: {0}")]
    DatabaseError(String),
}

#[derive(Debug)]
pub struct PoolInfo {
    pub address: String,
    pub token0: String,
    pub token1: String,
    pub reserve0: U256,
    pub reserve1: U256,
    pub fee: U256,
    pub stable: bool,
    pub liquidity: U256,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    
    let pool_address_str = "0x4d75393669a13f9584e9f17c6f1a1dc36d7bf8cb"; // pool address
    let token_in_str = "0x4200000000000000000000000000000000000006";

    // let pool_address_str = "0x4d75393669a13f9584e9f17c6f1a1dc36d7bf8cb"; //stable pool
    // let token_in_str = "0x4200000000000000000000000000000000000006"; 


    let amount_in = U256::from(1_000_000_000u64);



   
    let pool_address = Address::from_str(pool_address_str)?;
    let token_in_address = Address::from_str(token_in_str)?;

   
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgresql://postgres:lwj338820@localhost:5432/aerodrome1".to_string());

    let db_pool = PgPool::connect(&database_url).await?;
    println!("✅ connect to database\n");

    let pool_info = sqlx::query(
        "SELECT token0, token1, stable FROM pool_created_events WHERE LOWER(pool) = $1 LIMIT 1"
    )
    .bind(pool_address_str.to_lowercase())
    .fetch_optional(&db_pool)
    .await?;

    let (token0, token1, _stable) = match pool_info {
        Some(info) => {
            let token0_str: String = info.get("token0");
            let token1_str: String = info.get("token1");
            let stable: bool = info.get("stable");

           
            (
                Address::from_str(&token0_str).unwrap(),
                Address::from_str(&token1_str).unwrap(),
                stable
            )
        }
        None => {
            return Err(format!("pool {} not found", pool_address_str).into());
        }
    };

  
    let mut pool = Pool::new(pool_address, token0, token1);


    pool.set_database(db_pool);

    // provider only for stable
    pool.set_rpc_provider("https://base-mainnet.g.alchemy.com/v2/nBl3y7lQdVEi1IfzUk0ja_E5PG1Aw9Ux")?;



    pool.update_info().await?;


    println!("  Reserve0: {}", pool.reserve0);
    println!("  Reserve1: {}", pool.reserve1);
    println!("  Stable: {}", pool.stable);

    let fee_rate = format!("{}%", pool.fee as f64 / 100.0);
    println!("  fee: {} ({})\n", pool.fee, fee_rate);


    match pool.get_amount_out(amount_in, token_in_address) {
        Ok(amount_out) => {
            println!("  📥 input: {} ", amount_in);
            println!("  📤 output: {} ", amount_out);

            if amount_in > U256::ZERO {
                let _rate = amount_out.as_limbs()[0] as f64 / amount_in.as_limbs()[0] as f64;
            }

            let total_input_reserve = if token_in_address == token0 { pool.reserve0 } else { pool.reserve1 };
            if total_input_reserve > U256::ZERO {
                let _impact_percent = (amount_in.as_limbs()[0] as f64 / total_input_reserve.as_limbs()[0] as f64) * 100.0;

            }


        }
        Err(e) => {
            println!("❌ calculation error: {}", e);
            return Err(format!("outamount calculation error: {}", e).into());
        }
    }

    println!("\n📋 Pool message:");
    let pool_info = pool.get_pool_info();
    println!("  address: {}", pool_info.address);
    println!("  Token0: {}", pool_info.token0);
    println!("  Token1: {}", pool_info.token1);
    println!("  Reserve0: {}", pool_info.reserve0);
    println!("  Reserve1: {}", pool_info.reserve1);
    println!("  fee: {}", pool_info.fee);
    println!("  stable: {}", pool_info.stable);
    println!("  liquidity: {}", pool_info.liquidity);

    if pool.stable {
        println!("  Decimal0: {}", pool.decimal0);
        println!("  Decimal1: {}", pool.decimal1);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    /// Test data structure for pool validation
    #[derive(Debug)]
    struct PoolTestCase {
        pool_address: &'static str,
        token0: &'static str,
        token1: &'static str,
        stable: bool,
        expected_fee: u32,
        test_amount_in: U256,
        description: &'static str,
    }

    fn get_stable_pools() -> [PoolTestCase; 10] {
        [
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000001",
                token0: "0x833589fcd6edb6e08f4c7c32d4f71b54bda02913",
                token1: "0xa0b86a33e6040865e02ac85b7e8b0f7c1f92f0bc",
                stable: true,
                expected_fee: 3,
                test_amount_in: U256::from_str("1000000000000000000000").unwrap(), // 1000 tokens
                description: "Stable Pool 1 - Custom fee 3",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000002",
                token0: "0xa0b86a33e6040865e02ac85b7e8b0f7c1f92f0bc",
                token1: "0x50c5725949a6f0c72e6c4a641f24049a917db0cb",
                stable: true,
                expected_fee: 4,
                test_amount_in: U256::from_str("500000000000000000000").unwrap(), // 500 tokens
                description: "Stable Pool 2 - Custom fee 4",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000003",
                token0: "0x833589fcd6edb6e08f4c7c32d4f71b54bda02913",
                token1: "0x50c5725949a6f0c72e6c4a641f24049a917db0cb",
                stable: true,
                expected_fee: 5, // Default stable fee
                test_amount_in: U256::from_str("750000000000000000000").unwrap(), // 750 tokens
                description: "Stable Pool 3 - Default fee 5",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000004",
                token0: "0xa0b86a33e6040865e02ac85b7e8b0f7c1f92f0bc",
                token1: "0xd9aaffff5c32f00e53e2d3e8cd9e96c067b9bbf2",
                stable: true,
                expected_fee: 2,
                test_amount_in: U256::from_str("1200000000000000000000").unwrap(), // 1200 tokens
                description: "Stable Pool 4 - Custom fee 2",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000005",
                token0: "0x833589fcd6edb6e08f4c7c32d4f71b54bda02913",
                token1: "0xa88594d404727625a9437c3f886c7643872296ae",
                stable: true,
                expected_fee: 6,
                test_amount_in: U256::from_str("900000000000000000000").unwrap(), // 900 tokens
                description: "Stable Pool 5 - Custom fee 6",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000006",
                token0: "0xa0b86a33e6040865e02ac85b7e8b0f7c1f92f0bc",
                token1: "0xa88594d404727625a9437c3f886c7643872296ae",
                stable: true,
                expected_fee: 5, // Default stable fee
                test_amount_in: U256::from_str("1500000000000000000000").unwrap(), // 1500 tokens
                description: "Stable Pool 6 - Default fee 5",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000007",
                token0: "0x833589fcd6edb6e08f4c7c32d4f71b54bda02913",
                token1: "0xd9aaffff5c32f00e53e2d3e8cd9e96c067b9bbf2",
                stable: true,
                expected_fee: 8,
                test_amount_in: U256::from_str("2000000000000000000000").unwrap(), // 2000 tokens
                description: "Stable Pool 7 - Custom fee 8",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000008",
                token0: "0x50c5725949a6f0c72e6c4a641f24049a917db0cb",
                token1: "0xa88594d404727625a9437c3f886c7643872296ae",
                stable: true,
                expected_fee: 5, // Default stable fee
                test_amount_in: U256::from(100_000_000_000u64), // 100 tokens (token0 has 6 decimals)
                description: "Stable Pool 8 - Default fee 5, different decimals",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000009",
                token0: "0xa0b86a33e6040865e02ac85b7e8b0f7c1f92f0bc",
                token1: "0x50c5725949a6f0c72e6c4a641f24049a917db0cb",
                stable: true,
                expected_fee: 7,
                test_amount_in: U256::from_str("1100000000000000000000").unwrap(), // 1100 tokens
                description: "Stable Pool 9 - Custom fee 7, different decimals",
            },
            PoolTestCase {
                pool_address: "0xb000000000000000000000000000000000000010",
                token0: "0xd9aaffff5c32f00e53e2d3e8cd9e96c067b9bbf2",
                token1: "0xa88594d404727625a9437c3f886c7643872296ae",
                stable: true,
                expected_fee: 10,
                test_amount_in: U256::from_str("2500000000000000000000").unwrap(), // 2500 tokens
                description: "Stable Pool 10 - Custom fee 10",
            },
        ]
    }

    async fn setup_test_database() -> Result<PgPool, Box<dyn std::error::Error>> {
        let database_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgresql://postgres:lwj338820@localhost:5432/fast_pool_tracker".to_string());

        let pool = PgPool::connect(&database_url).await?;
        Ok(pool)
    }

    #[tokio::test]
    async fn test_stable_pool_initialization() -> Result<(), Box<dyn std::error::Error>> {
        let db_pool = setup_test_database().await?;
        let stable_pools = get_stable_pools();

        for test_case in &stable_pools {
            let pool_address = Address::from_str(test_case.pool_address)?;
            let token0 = Address::from_str(test_case.token0)?;
            let token1 = Address::from_str(test_case.token1)?;

            let mut pool = Pool::new(pool_address, token0, token1);
            pool.set_database(db_pool.clone());

            if test_case.stable {
                pool.set_rpc_provider("https://base-mainnet.g.alchemy.com/v2/nBl3y7lQdVEi1IfzUk0ja_E5PG1Aw9Ux")?;
            }

            pool.update_info().await?;

            assert_eq!(pool.stable, test_case.stable,
                "Pool {} should be stable: {}", test_case.pool_address, test_case.stable);
            assert_eq!(pool.fee, test_case.expected_fee,
                "Pool {} should have fee: {}", test_case.pool_address, test_case.expected_fee);

            println!("✅ {} - Fee: {}, Stable: {}",
                test_case.description, pool.fee, pool.stable);
        }

        Ok(())
    }

    #[tokio::test]
    async fn test_amount_out_calculation() -> Result<(), Box<dyn std::error::Error>> {
        let db_pool = setup_test_database().await?;
        let stable_pools = get_stable_pools();

        for test_case in &stable_pools {
            let pool_address = Address::from_str(test_case.pool_address)?;
            let token0 = Address::from_str(test_case.token0)?;
            let token1 = Address::from_str(test_case.token1)?;

            let mut pool = Pool::new(pool_address, token0, token1);
            pool.set_database(db_pool.clone());

            if test_case.stable {
                pool.set_rpc_provider("https://base-mainnet.g.alchemy.com/v2/nBl3y7lQdVEi1IfzUk0ja_E5PG1Aw9Ux")?;
            }

            pool.update_info().await?;

            // Skip if no liquidity
            if pool.reserve0 == U256::ZERO || pool.reserve1 == U256::ZERO {
                println!("⚠️  Skipping {} - No liquidity", test_case.description);
                continue;
            }

            // Test token0 -> token1 swap
            match pool.get_amount_out(test_case.test_amount_in, token0) {
                Ok(amount_out) => {
                    println!("📈 {} Token0->Token1:", test_case.description);
                    println!("  Input: {}", test_case.test_amount_in);
                    println!("  Output: {}", amount_out);
                    println!("  Fee: {}%", pool.fee as f64 / 100.0);

                    assert!(amount_out > U256::ZERO, "Amount out should be greater than zero");
                },
                Err(e) => {
                    println!("❌ {} Token0->Token1 failed: {}", test_case.description, e);
                }
            }
        }

        Ok(())
    }
}