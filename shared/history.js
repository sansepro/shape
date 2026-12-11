// Shared period definitions keep API resolution and UI polling in agreement.
export const MINUTE_MS=60000;
export const DAY_MS=1440*MINUTE_MS;
export const HISTORY_PERIODS=[
  [5,'5 минут',2000,2000], [15,'15 минут',2000,2000],
  [60,'1 час',MINUTE_MS,15000], [360,'6 часов',MINUTE_MS,30000],
  [1440,'24 часа',5*MINUTE_MS,60000], [4320,'3 дня',15*MINUTE_MS,60000],
  [10080,'7 дней',30*MINUTE_MS,120000], [20160,'14 дней',60*MINUTE_MS,300000],
  [43200,'30 дней',60*MINUTE_MS,300000]
];
export const HISTORY_OPTIONS=HISTORY_PERIODS.map(([minutes,label])=>[minutes,label]);
export const historyPeriod=minutes=>HISTORY_PERIODS.find(p=>p[0]===minutes)||HISTORY_PERIODS[1];
export const historyStep=minutes=>historyPeriod(minutes)[2];
export const historyRefresh=minutes=>historyPeriod(minutes)[3];
