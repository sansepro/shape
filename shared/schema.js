// External units: Mbit/s, seconds, percent, MB. Shared by the API and Svelte.
const number=(key,label,value,min,max,step=1,unit='')=>({key,label,value,min,max,step,unit,type:'number'});
const select=(key,label,value,options)=>({key,label,value,options,type:'select'});
const toggle=(key,label,value)=>({key,label,value,type:'boolean'});
export const policyFields=[
 select('mode','Режим','adaptive',[['fixed','Фиксированный'],['adaptive','Адаптивный'],['congestion','По загрузке'],['hybrid','Гибридный'],['quota','По квоте'],['fair_use','Общий канал']]),
 number('speed_client','Максимум',10,1,100000,1,'Мбит/с'),number('speed_client_min','Минимум',2,1,100000,1,'Мбит/с'),
 number('shape','До снижения',60,0,86400,.1,'с'),number('ramp','Плавное снижение',60,2,86400,.1,'с'),number('recovery','До возврата',30,2,86400,.1,'с'),
 number('threshold','Порог нагрузки',70,1,100,.1,'%'),number('idle_pct','Порог простоя',20,0,99.99,.1,'%'),number('average_window','Усреднение',10,0,120,.1,'с'),number('decay','Спад таймера',.5,0,10,.1),number('recovery_ramp','Плавный возврат',15,0,86400,.1,'с'),number('congestion_threshold','Порог канала',80,1,100,.1,'%'),number('quota_mb','Квота',1000,1,9000000000,1,'МБ'),number('quota_window','Окно квоты',30,1,86400,1,'с'),number('quota_penalty','Время ограничения',15,1,86400,1,'с')
];
export const settingGroups=[
 {name:'Канал',fields:[number('max_limit','Общий лимит',100,1,100000,1,'Мбит/с'),{key:'interface',label:'Интерфейс',type:'text',value:'auto'},toggle('dry_run','Режим проверки',true)]},
 {name:'Политика по умолчанию',fields:policyFields},
 {name:'События и API',fields:[select('event_backend','Транспорт событий','unix',[['unix','Unix Socket'],['http','HTTP']]),{key:'unix_socket',label:'Unix-сокет',type:'text',value:'@shape'},number('webhook_port','Порт локального API',9876,1,65535),number('max_http','Лимит соединений',256,16,4096)]},
 {name:'Сетевые backend',fields:[select('socket_backend','Сокеты','auto',[['auto','Авто'],['netlink','SOCK_DIAG'],['ss','ss']]),select('network_backend','Сеть','auto',[['auto','Авто'],['netlink','RTNETLINK'],['tc','TC Batch']]),select('classifier_backend','Классификатор','flower',[['auto','Авто'],['flower','Flower'],['ebpf','eBPF']]),select('stats_backend','Счётчики','auto',[['auto','Авто'],['netlink','RTNETLINK'],['tc','TC']])]},
 {name:'Производительность',fields:[number('max_flows','Соединения',65536,1,262144),number('sample_interval','Интервал замера',2000,500,5000,1,'мс'),number('batch_ms','Пакетная обработка',100,10,500,1,'мс'),number('socket_lookup_threshold','Порог поиска сокетов',16,0,256),number('workers','Рабочие потоки',2,1,16),number('queue_size','Размер очереди',8192,128,262144),number('reconcile_interval','Сверка правил',30,0,3600,1,'с')]},
 {name:'Состояние и метрики',fields:[toggle('persist_state','Сохранять состояние',true),number('state_ttl','Срок состояния',86400,60,604800,1,'с'),toggle('metrics','Prometheus',true)]}
];
export const settingFields=settingGroups.flatMap(g=>g.fields);
export const defaults=Object.fromEntries(settingFields.map(f=>[f.key,f.value]));
export const defaultRules=Object.fromEntries(policyFields.map(f=>[f.key,f.value]));
export const modeLabel=v=>policyFields[0].options.find(([k])=>k===v)?.[1]??v;
