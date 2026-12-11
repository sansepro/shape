import {registrationView} from './model.js';
export function deployment(node,token,publicUrl){
  const config=node.desired.settings;
  const registration=registrationView(node);
  const displayToken=!node.fingerprint&&node.enabled&&registration.registration_active?(token??registration.token):null;
  const rule={network:'tcp,udp',webhook:{url:config.event_backend==='unix'?`${config.unix_socket}:/api/connection`:`http://127.0.0.1:${config.webhook_port}/api/connection`,headers:{'X-API-Key':config.webhook_token},deduplication:0},outboundTag:'DIRECT'};
  return {id:node.id,...registration,token:displayToken,controller_url:publicUrl,compose:`services:
  shape-agent:
    image: ghcr.io/sansepro/shape-agent:latest
    container_name: shape-agent
    restart: unless-stopped
    network_mode: "service:remnanode"
    environment:
      SHAPE_CONTROLLER_URL: ${JSON.stringify(publicUrl)}
${displayToken?`      SHAPE_REGISTRATION_TOKEN: ${JSON.stringify(displayToken)}\n`:''}    cap_drop: [ALL]
    cap_add: [NET_ADMIN, BPF]
    security_opt: ["no-new-privileges:true"]
    read_only: true
    volumes:
      - ./shape-data:/data
    stop_grace_period: 60s
    logging:
      driver: json-file
      options:
        max-size: "10m"
        max-file: "3"
    healthcheck:
      test: ["CMD", "shape", "health"]
      interval: 30s
      timeout: 5s
      retries: 3
      start_period: 30s
`,routing_rule:JSON.stringify(rule,null,2)};
}
