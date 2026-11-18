import type { Dashboard, GmailCandidate, GmailStatus, GmailSyncSummary, Goal, MoneyState, Report, Simulation, Transaction, InvestmentBrokerAccount, InvestmentBrokerCatalogue, InvestmentLedger, PooledInvestment, InvestmentMarketDataStatus, EodRefreshResult, InvestmentModulePreference } from './types';

export async function request<T>(endpoint: string, init?: RequestInit): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api${endpoint}`, { ...init, headers: { 'Content-Type': 'application/json', ...init?.headers } });
  } catch {
    throw new Error('Cannot reach the local API. Is the Rust backend running on 127.0.0.1:9998?');
  }
  let data: unknown;
  try { data = await response.json(); } catch { data = null; }
  if (!response.ok) {
    const detail = data && typeof data === 'object' && 'detail' in data ? String(data.detail) : `Request failed (${response.status})`;
    throw new Error(detail);
  }
  return data as T;
}
export const api = {
  dashboard: () => request<Dashboard>('/dashboard'),
  investmentModule: () => request<InvestmentModulePreference>('/features/investments'),
  setInvestmentModule: (enabled:boolean) =>
    request<InvestmentModulePreference>('/features/investments',{
      method:'POST',body:JSON.stringify({enabled})}),
  investmentPool: () => request<PooledInvestment>('/investments/pool'),
  investmentPoolCash: (amount:number,as_of:string,note='') =>
    request<{ok:boolean}>('/investments/pool/cash',{
      method:'POST',body:JSON.stringify({amount,as_of,note})}),
  investmentPoolDividend: (payload:{request_id:string;ticker:string;date:string;amount:number;note:string}) =>
    request<{id:number;ok:boolean}>('/investments/pool/dividends',{
      method:'POST',body:JSON.stringify(payload)}),
  investmentPoolReinvest: (payload:{request_id:string;ticker:string;date:string;lots:number;price:number;fee:number;note:string;included_in_opening:boolean}) =>
    request<{id:number;ok:boolean}>('/investments/pool/reinvestments',{
      method:'POST',body:JSON.stringify(payload)}),
  investmentLedger: () => request<InvestmentLedger>('/investments/ledger'),
  investmentOpeningPosition: (payload:{request_id:string;ticker:string;date:string;
    lots:number;average_buy:string;note:string;allocations:{participant_id:number;lots:number}[]}) =>
    request<{id:number;ok:boolean}>('/investments/opening/positions',{
      method:'POST',body:JSON.stringify(payload)}),
  investmentOpeningCash: (payload:{request_id:string;participant_id:number;
    date:string;amount:number;note:string}) =>
    request<{id:number;ok:boolean}>('/investments/opening/cash',{
      method:'POST',body:JSON.stringify(payload)}),
  reverseInvestmentOpeningPosition: (id:number,reason:string) =>
    request<{ok:boolean}>('/investments/opening/positions/'+id+'/reverse',{
      method:'POST',body:JSON.stringify({reason})}),
  reverseInvestmentOpeningCash: (id:number,reason:string) =>
    request<{ok:boolean}>('/investments/opening/cash/'+id+'/reverse',{
      method:'POST',body:JSON.stringify({reason})}),
  investmentMarketDataStatus: () =>
    request<InvestmentMarketDataStatus>('/investments/market-data/status'),
  refreshInvestmentEod: () =>
    request<EodRefreshResult>('/investments/market-data/refresh',{method:'POST'}),
  investmentParticipant: (name:string) => request<{id:number;ok:boolean}>(
    '/investments/participants',{method:'POST',body:JSON.stringify({name})}),
  investmentCash: (payload:{request_id:string;participant_id:number;direction:'contribution'|'withdrawal';amount:number;date:string;note:string}) =>
    request<{id:number;ok:boolean}>('/investments/cash',{method:'POST',body:JSON.stringify(payload)}),
  investmentTrade: (payload:{request_id:string;side:'buy'|'sell';ticker:string;date:string;price:number;lots:number;fee:number;note:string;allocations:{participant_id:number;lots:number}[]}) =>
    request<{id:number;ok:boolean}>('/investments/trades',{method:'POST',body:JSON.stringify(payload)}),
  investmentQuote: (payload:{ticker:string;price:number;as_of:string}) =>
    request<{ok:boolean}>('/investments/quotes',{method:'POST',body:JSON.stringify(payload)}),
  reverseInvestmentTrade: (id:number,reason:string) =>
    request<{ok:boolean}>('/investments/trades/'+id+'/reverse',{
      method:'POST',body:JSON.stringify({reason})}),
  reverseInvestmentCash: (id:number,reason:string) =>
    request<{ok:boolean}>('/investments/cash/'+id+'/reverse',{
      method:'POST',body:JSON.stringify({reason})}),
  investmentBrokers: () => request<InvestmentBrokerCatalogue>('/investments/brokers'),
  investmentAccount: () => request<InvestmentBrokerAccount>('/investments/account'),
  selectInvestmentBroker: (broker_code: string) => request<InvestmentBrokerAccount>(
    '/investments/account', {method:'POST',body:JSON.stringify({broker_code})}
  ),

  gmailStatus: () => request<GmailStatus>('/gmail/status'),
  gmailConnect: () => request<{ authorization_url: string }>('/gmail/connect', { method: 'POST' }),
  gmailDisconnect: () => request<{ ok: boolean }>('/gmail/disconnect', { method: 'POST' }),
  gmailSync: () => request<GmailSyncSummary>('/gmail/sync', { method: 'POST' }),
  gmailReprocessWeek: () => request<GmailSyncSummary>('/gmail/sync?days=7&reprocess=true', { method: 'POST' }),
  gmailReprocessMonth: () => request<GmailSyncSummary>('/gmail/sync?days=30&reprocess=true', { method: 'POST' }),
  gmailCandidates: () => request<GmailCandidate[]>('/gmail/candidates'),
  gmailApprove: (id: number, category: string, remember_merchant = false) => request<{ ok: boolean }>('/gmail/candidates/' + id + '/approve', { method: 'POST', body: JSON.stringify({ category, remember_merchant }) }),
  gmailReject: (id: number) => request<{ ok: boolean }>('/gmail/candidates/' + id + '/reject', { method: 'POST' }),
  transactions: () => request<Transaction[]>('/transactions'),
  manualIncome: (entry: {date:string;source:string;amount:number;note:string}) =>
    request<{ok:boolean;id:number}>('/transactions/income',{
      method:'POST',body:JSON.stringify(entry),
    }),
  reports: () => request<Report>('/reports'),
  simulator: (price: number, saved: number, monthly?: number, targetMonths = 6, plannedMonthly?: number) =>
    request<Simulation>(`/simulator?price=${Math.max(1, Math.round(price))}&saved=${Math.max(0, Math.round(saved))}&target_months=${Math.max(1, Math.min(120, Math.round(targetMonths)))}${monthly === undefined ? '' : `&monthly=${Math.round(monthly)}`}${plannedMonthly === undefined ? '' : `&planned_monthly=${Math.round(plannedMonthly)}`}`),
  correctCategory: (id: number, category: string, remember_merchant: boolean) => request<{ ok: boolean }>(`/transactions/${id}/category`, { method: 'PATCH', body: JSON.stringify({ category, remember_merchant }) }),
  createGoal: (name: string, target: number) => request<Goal>('/goals', { method: 'POST', body: JSON.stringify({ name, target }) }),
  allocate: (id: number, amount: number) => request<{ ok: boolean }>(`/goals/${id}/allocate`, { method: 'POST', body: JSON.stringify({ amount }) }),
  reconcile: (balance: number, mode: 'opening' | 'current') => request<MoneyState>('/balance/reconcile', { method: 'POST', body: JSON.stringify({ balance, mode }) }),
};
