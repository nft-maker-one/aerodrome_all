DROP TABLE IF EXISTS pool_created_events;
CREATE TABLE IF NOT EXISTS pool_created_events (
    id TEXT PRIMARY KEY,
    token0 TEXT NOT NULL,
    token1 TEXT NOT NULL,
    stable BOOLEAN NOT NULL,
    pool TEXT NOT NULL,
    pool_index TEXT NOT NULL,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);


DROP TABLE IF EXISTS mint_events;
CREATE TABLE IF NOT EXISTS mint_events (
    id TEXT PRIMARY KEY,
    pool TEXT NOT NULL,
    sender TEXT NOT NULL,
    amount0 TEXT NOT NULL,
    amount1 TEXT NOT NULL,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);


DROP TABLE IF EXISTS burn_events;
CREATE TABLE IF NOT EXISTS burn_events (
    id TEXT PRIMARY KEY,
    pool TEXT NOT NULL,
    sender TEXT NOT NULL,
    to_address TEXT NOT NULL,
    amount0 TEXT NOT NULL,
    amount1 TEXT NOT NULL,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);



DROP TABLE IF EXISTS swap_events;
CREATE TABLE IF NOT EXISTS swap_events (
    id TEXT PRIMARY KEY,
    pool TEXT NOT NULL,
    sender TEXT NOT NULL,
    to_address TEXT NOT NULL,
    amount0_in TEXT NOT NULL,
    amount1_in TEXT NOT NULL,
    amount0_out TEXT NOT NULL,
    amount1_out TEXT NOT NULL,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);


DROP TABLE IF EXISTS fees_events;
CREATE TABLE IF NOT EXISTS fees_events (
    id TEXT PRIMARY KEY,
    pool TEXT NOT NULL,
    sender TEXT NOT NULL,
    amount0 TEXT NOT NULL,  -- token0手续费数量
    amount1 TEXT NOT NULL,  -- token1手续费数量
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

DROP TABLE IF EXISTS custom_fee_events;
CREATE TABLE IF NOT EXISTS custom_fee_events (
    id TEXT PRIMARY KEY,
    pool TEXT NOT NULL,
    fee TEXT NOT NULL,      -- 自定义手续费值
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

-- pool_reserves 表已移除，reserve计算将在 liquidity_pool_fast.rs 中进行

CREATE INDEX IF NOT EXISTS idx_pool_created_events_pool_fast ON pool_created_events(pool);
CREATE INDEX IF NOT EXISTS idx_mint_events_pool_fast ON mint_events(pool);
CREATE INDEX IF NOT EXISTS idx_burn_events_pool_fast ON burn_events(pool);
CREATE INDEX IF NOT EXISTS idx_swap_events_pool_fast ON swap_events(pool);

CREATE INDEX IF NOT EXISTS idx_fees_events_pool_fast ON fees_events(pool);
CREATE INDEX IF NOT EXISTS idx_custom_fee_events_pool_fast ON custom_fee_events(pool);