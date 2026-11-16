export interface MoneyState { bank_balance: number; reserved: number; available: number; unfunded: number; last_verified: string | null }
export interface Transaction { id: number; source_id: string; date: string; merchant: string; amount: number; kind: 'income' | 'expense'; method: string; category: string; needs_review: number; description: string }
export interface Goal { id: number; name: string; target: number; allocated: number; funded: number; progress: number }
export interface Dashboard {
  balance: MoneyState; totals: { income: number; expense: number }; score: number | null;
  score_disclaimer: string; goals: Goal[]; streak_weeks: number; review_count: number;
  transactions: Transaction[]; categories: Record<string, number>; methods: Record<string, number>;
  sync: { enabled: boolean; mode: string; interval_minutes: number; message: string }
}
export interface Scenario { label: string; monthly: number; months: number | null }
export interface Simulation { price: number; saved: number; needed: number; monthly_capacity: number; scenarios: Scenario[]; disclaimer: string }
export interface Report { months: { month: string; income: number; expense: number }[]; categories: Record<string, number>; totals: { income: number; expense: number } }
export type Page = 'Dashboard' | 'Transactions' | 'Simulator' | 'Goals' | 'Reports';
export type Drawer = 'balance' | 'reserved' | 'score' | 'sync' | 'cashflow' | 'categories' | 'streak' | 'none';
