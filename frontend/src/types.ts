export interface MoneyState {
  bank_balance: number;
  estimated_balance: number;
  net_change: number;
  balance_mode: 'opening' | 'current' | 'demo';
  anchor_date: string | null;
  reserved: number; available: number; unfunded: number; last_verified: string | null;
}
export interface Transaction { id: number; source_id: string; date: string; merchant: string; amount: number; kind: 'income' | 'expense'; method: string; category: string; needs_review: number; description: string }
export interface Goal { id: number; name: string; target: number; allocated: number; funded: number; progress: number }
export interface Dashboard {
  data_mode?: 'demo' | 'personal';
  balance: MoneyState; totals: { income: number; expense: number }; score: number | null;
  month_to_date?: { income: number; expense: number };
  score_details?: { period: string; income: number; expense: number; net: number;
    excluded_transactions: number; formula: string; reason: string };
  score_disclaimer: string; goals: Goal[]; streak_weeks: number; review_count: number;
  review_breakdown?: { recorded: number; gmail_pending: number; gmail_income_pending: number };
  transactions: Transaction[]; categories: Record<string, number>; methods: Record<string, number>;
  sync: { enabled: boolean; mode: string; interval_minutes: number; message: string;
    connected?: boolean; configured?: boolean; senders_configured?: boolean; personal_mode?: boolean;
    pending?: number; last_sync?: string | null; last_error?: string | null; }
}
export interface Scenario { label: string; monthly: number; months: number | null }
export interface Simulation {
  price: number; saved: number; needed: number; monthly_capacity: number;
  target_months?: number; required_monthly?: number; monthly_shortfall?: number;
  planned_monthly?: number; planned_months?: number | null;
  plan_monthly_gap?: number; plan_source?: 'user' | 'target'; plan_supported?: boolean;
  capacity_basis?: string; capacity_explanation?: string; completed_months_used?: number;
  month_to_date?: { income: number; expense: number };
  scenarios: Scenario[]; disclaimer: string;
}
export interface Report { months: { month: string; income: number; expense: number }[]; categories: Record<string, number>; totals: { income: number; expense: number } }
export type Page = 'Dashboard' | 'Transactions' | 'Simulator' | 'Goals' | 'Investments' | 'Reports';
export interface InvestmentBroker {
  code: string; name: string; legal_name: string;
}
export interface InvestmentBrokerCatalogue {
  brokers: InvestmentBroker[]; default_broker_code: string; curated_as_of: string;
  sources: string[]; disclaimer: string;
}
export interface InvestmentHolding {
  participant_id:number;participant:string;ticker:string;shares:number;lots:number;
  cost_basis:number;average_price:number;realized_pnl:number;quote:number|null;
  quote_date:string|null;quote_source:string|null;
  market_value:number|null;unrealized_pnl:number|null;
}
export interface InvestmentParticipantSummary {
  id:number;name:string;cash_balance:number;remaining_cost_basis:number;
  realized_pnl:number;market_value:number|null;unrealized_pnl:number|null;total_equity:number|null;
}
export interface InvestmentOverview {
  mode:'manual_internal_recordkeeping';disclaimer:string;
  participants:InvestmentParticipantSummary[];holdings:InvestmentHolding[];
  cash_total:number;cost_basis_total:number;market_value:number|null;
  unrealized_pnl:number|null;realized_pnl:number;equity_total:number|null;
  unpriced_tickers:string[];trade_count:number;
}
export interface InvestmentCashEvent {
  id:number;participant_id:number;participant:string;direction:'contribution'|'withdrawal';
  amount:number;date:string;note:string;
}
export interface InvestmentTradeAllocation {
  participant_id:number;participant:string;lots:number;fee:number;
  released_basis:number;realized_pnl:number;
}
export interface InvestmentTrade {
  id:number;date:string;ticker:string;side:'buy'|'sell';lots:number;
  price:number;fee:number;note:string;allocations:InvestmentTradeAllocation[];
}
export interface InvestmentOpeningAllocation {
  participant_id:number;participant:string;lots:number;cost_basis:number;
}
export interface InvestmentOpeningPosition {
  id:number;ticker:string;date:string;lots:number;
  average_buy:number;cost_basis:number;note:string;
  allocations:InvestmentOpeningAllocation[];
}
export interface InvestmentOpeningCash {
  id:number;participant_id:number;participant:string;date:string;amount:number;note:string;
}
export interface InvestmentOpeningAudit {
  id:number;event_type:'reverse_opening_position'|'reverse_opening_cash';
  target_id:number;recorded_at:string;reason:string;
}
export interface PooledInvestor {
  id:number;name:string;contribution:number;ownership_percent:number;
  unrealized_pnl:number|null;dividends_received:number;estimated_equity:number|null;
}
export interface PooledHolding {
  ticker:string;lots:number;average_buy:number;cost_basis:number;
  opening_as_of:string|null;
  close:number|null;close_as_of:string|null;price_source:string|null;
  market_value:number|null;unrealized_pnl:number|null;
}
export interface PooledCash {as_of:string|null;initial:number|null;balance:number|null;status:"unknown"|"dividend_ledger_only"|"reconciled_baseline"}
export interface PooledDividend {id:number;ticker:string;date:string;amount:number;note:string;allocations:{investor:string;amount:number}[]}
export interface PooledReinvestment {id:number;ticker:string;date:string;lots:number;price:number;fee:number;cost:number;note:string;included_in_opening:boolean}
export interface PooledCashRevision {
  previous_amount:number;previous_as_of:string;
  corrected_amount:number;corrected_as_of:string;reason:string;recorded_at:string;
}
export interface PooledInvestment {
  investors:PooledInvestor[];contribution_total:number;positions:PooledHolding[];
  cash_revisions:PooledCashRevision[];
  total_cost_basis:number;market_value:number|null;unrealized_pnl:number|null;
  cash:PooledCash;total_equity:number|null;dividend_cash_available:number;
  dividends:PooledDividend[];reinvestments:PooledReinvestment[];
  legacy_trades_unreconciled:number;disclaimer:string;
}
export interface InvestmentMarketDataStatus {
  provider:'manual'|'api_co_id';
  connection_status:'not_connected'|'configured';
  licensed_vendor_entitlement_confirmed:boolean;
  key_configured:boolean;
  live_quotes_enabled:false;
  refresh_mode:'manual_input_only'|'manual_on_demand'|'daily_eod_catchup';
  max_symbols_per_refresh:number;
  total_held_symbols:number;
  disclaimer:string;
  symbols:{ticker:string;quote_as_of:string|null;source:string|null;
    data_kind:'manual'|'end_of_day'|null;stale:boolean|null;
    last_provider_attempt:string|null;
    last_provider_result:string|null;
    last_provider_error_code:string|null;
    real_time:false}[];
}
export interface EodRefreshResult {
  provider:'api_co_id';data_kind:'end_of_day';
  attempted:number;updated:number;unchanged:number;skipped:number;
  rejected:number;failed:number;attempted_tickers:string[];message:string;
}
export interface InvestmentAuditEntry {
  id:number;event_type:'reverse_trade'|'reverse_cash';target_id:number;
  recorded_at:string;reason:string;
}
export interface InvestmentLedger {
  overview:InvestmentOverview;cash_events:InvestmentCashEvent[];trades:InvestmentTrade[];
  opening_positions:InvestmentOpeningPosition[];opening_cash:InvestmentOpeningCash[];
  opening_audit_events:InvestmentOpeningAudit[];
  audit_events:InvestmentAuditEntry[];
}
export interface InvestmentBrokerAccount {
  broker_code:string; broker_name:string; legal_name:string;
  selected_by_user:boolean; editable:boolean; account_type:'personal';
  connection_status:'not_connected';has_live_broker_connection:boolean;
}

export type Drawer = 'balance' | 'reserved' | 'score' | 'sync' | 'cashflow' | 'categories' | 'streak' | 'modules' | 'none';
export interface InvestmentModulePreference {
  enabled:boolean;
  can_enable:boolean;
  data_preserved_on_disable:boolean;
}

export interface GmailStatus {
  enabled: boolean; mode: string; connected: boolean; configured: boolean; personal_mode: boolean;
  senders_configured: boolean; interval_minutes: number; last_sync: string | null;
  last_attempt?:string|null;last_scan_truncated?:boolean;
  last_scan_window_days?:number|null;catchup_next_window_days?:number|null;
  backfill_progress?:null|{
    state:'in_progress'|'needs_attention';
    pending_windows:number;
    blocked_windows:number;
    completed_windows:number;
    split_windows:number;
    range_start:string|null;
    range_end:string|null;
  };
  history_gap_uncovered?:boolean;initial_coverage_notice?:string|null;
  pending: number; last_error: string | null; message: string;
  reconnect_required?:boolean;
  last_recorded_gmail_transaction?:string | null;
  import_inactive_30_days?:boolean | null;
}
export interface GmailCandidate {
  id: number; date: string; merchant: string; amount: number;
  kind: 'income' | 'expense'; method: string; category: string;
  suggested_category?: string | null;
  suggestion_source?: 'remembered_rule' | 'confirmed_history' | 'parser_rule' | 'income_kind' | null;
  can_remember_merchant?: boolean;
}
export interface GmailSyncSummary {
  scanned: number; reprocessed?: number; pending_added: number; skipped: number;
  income_candidates_added?: number; expense_candidates_added?: number;
  duplicates: number; truncated: boolean; diagnostics?: Record<string, number>;
}
