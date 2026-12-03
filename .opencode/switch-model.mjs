#!/usr/bin/env node
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..");
const configPath = join(repoRoot, "opencode.json");

const defaultModel = "nvidia/step-256k";
const primaryModels = {
  planner: "nvidia/ultra-256k",
  coder: "nvidia/ds-flash-256k",
  sweeper: "nvidia/laguna-256k",
  "fast-worker": "nvidia/lightning-256k",
  "vision-qa": "nvidia/vl-super-128k",
};

const roleChains = {
  planner: [
    "nvidia/ultra-256k",
    "nvidia/step-1m",
    "nvidia/glm-flash-1m",
  ],
  coder: [
    "nvidia/ds-flash-256k",
    "nvidia/glm-flash-256k",
    "nvidia/minimax-256k",
    "nvidia/step-1m",
  ],
  sweeper: [
    "nvidia/laguna-256k",
    "nvidia/glm-flash-1m",
    "nvidia/step-1m",
  ],
  "fast-worker": [
    "nvidia/lightning-256k",
    "nvidia/glm-flash-128k",
    "nvidia/laguna-256k",
    "nvidia/minimax-256k",
  ],
  "vision-qa": [
    "nvidia/vl-super-128k",
    "nvidia/step-256k",
    "nvidia/minimax-256k",
  ],
};

const globalSafetyNet = [
  "nvidia/step-256k",
  "nvidia/vl-super-128k",
  "nvidia/lightning-256k",
];

const modelSequences = Object.fromEntries(
  Object.entries(roleChains).map(([agent, chain]) => [agent, [...new Set([...chain, ...globalSafetyNet])]]),
);

function usage(error) {
  if (error) console.error(`Error: ${error}`);
  console.error("Usage:");
  console.error("  node .opencode/switch-model.mjs show");
  console.error("  node .opencode/switch-model.mjs next <agent>");
  console.error("  node .opencode/switch-model.mjs set <agent> <provider/model>");
  console.error("  node .opencode/switch-model.mjs reset <agent>");
  console.error("Agents: planner, coder, sweeper, fast-worker, vision-qa");
  process.exit(1);
}

function readConfig() {
  try {
    return JSON.parse(readFileSync(configPath, "utf8"));
  } catch (error) {
    usage(`cannot read repo-local ${configPath}: ${error.message}`);
  }
}

function writeConfig(config) {
  writeFileSync(configPath, `${JSON.stringify(config, null, 2)}\n`);
}

function validateAgent(agent) {
  if (!Object.hasOwn(primaryModels, agent)) usage(`unknown agent '${agent}'`);
}

function validateModel(agent, model, config) {
  if (typeof model !== "string" || !model.startsWith("nvidia/")) {
    usage(`agent '${agent}' must use an NVIDIA model, received '${model}'`);
  }

  const modelId = model.slice("nvidia/".length);
  const models = config?.providers?.nvidia?.models;
  if (!models || !Object.hasOwn(models, modelId)) {
    usage(`NVIDIA model '${model}' is not configured in repo-local opencode.json`);
  }
}

function getAgentModel(config, agent) {
  return config?.agents?.[agent]?.model ?? primaryModels[agent];
}

function setAgentModel(agent, model) {
  const config = readConfig();
  validateAgent(agent);
  validateModel(agent, model, config);

  config.agents ??= {};
  config.agents[agent] ??= {};
  config.agents[agent].model = model;
  writeConfig(config);

  console.log(`${agent}: ${model}`);
}

function show() {
  const config = readConfig();
  console.log(`default: ${config.model ?? defaultModel}`);
  for (const agent of Object.keys(primaryModels)) {
    console.log(`${agent}: ${getAgentModel(config, agent)}`);
  }
}

function next(agent) {
  const config = readConfig();
  validateAgent(agent);

  const current = getAgentModel(config, agent);
  const sequence = modelSequences[agent];
  const currentIndex = sequence.indexOf(current);
  const nextIndex = currentIndex + 1 >= sequence.length ? 0 : currentIndex + 1;
  const model = currentIndex === -1 ? sequence[0] : sequence[nextIndex];

  setAgentModel(agent, model);
}

function main() {
  const [command, ...args] = process.argv.slice(2);
  if (!command) usage("missing command");

  if (command === "show") {
    if (args.length) usage("show takes no arguments");
    show();
    return;
  }

  if (command === "next") {
    if (args.length !== 1) usage("next takes exactly one agent");
    next(args[0]);
    return;
  }

  if (command === "set") {
    if (args.length !== 2) usage("set takes an agent and provider/model");
    setAgentModel(args[0], args[1]);
    return;
  }

  if (command === "reset") {
    if (args.length !== 1) usage("reset takes exactly one agent");
    setAgentModel(args[0], primaryModels[args[0]]);
    return;
  }

  usage(`unknown command '${command}'`);
}

main();