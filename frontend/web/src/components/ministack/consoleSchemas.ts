import type { SandboxServiceKind } from "../../api/types";

export interface ConsoleFieldDef {
  key: string;
  label: string;
  kind: "text" | "textarea" | "json" | "select";
  defaultValue?: string;
  placeholder?: string;
  options?: readonly string[];
}

export interface ConsoleActionDef {
  id: string;
  label: string;
  description: string;
  fields: readonly ConsoleFieldDef[];
  supportsLivePoll?: boolean;
}

export interface MiniStackConsoleTarget {
  nodeId: string;
  label: string;
  serviceKind: SandboxServiceKind;
  resourceName: string;
}

export const SERVICE_LABELS: Record<SandboxServiceKind, string> = {
  s3: "Amazon S3",
  lambda: "AWS Lambda",
  dynamo_db: "Amazon DynamoDB",
  sqs: "Amazon SQS",
  sns: "Amazon SNS",
  event_bridge: "Amazon EventBridge",
  kinesis: "Amazon Kinesis",
  api_gateway: "Amazon API Gateway",
  iam: "AWS IAM",
  kms: "AWS KMS",
  secrets_manager: "Secrets Manager",
  ssm: "SSM Parameter Store",
  cloud_watch_logs: "CloudWatch Logs"
};

export const CONSOLE_ACTIONS: Partial<Record<SandboxServiceKind, readonly ConsoleActionDef[]>> = {
  s3: [
    { id: "list_objects", label: "List Objects", description: "List keys in the local S3 bucket.", fields: [] },
    {
      id: "put_object",
      label: "Upload Object",
      description: "Put a text object into the local S3 bucket.",
      fields: [
        { key: "key", label: "Object Key", kind: "text", defaultValue: "sample.txt" },
        { key: "content", label: "Content", kind: "textarea", defaultValue: "hello from prompt2aws" }
      ]
    },
    {
      id: "get_object",
      label: "Read Object",
      description: "Fetch an object body from the local S3 bucket.",
      fields: [{ key: "key", label: "Object Key", kind: "text", defaultValue: "sample.txt" }]
    },
    {
      id: "delete_object",
      label: "Delete Object",
      description: "Delete an object from the local S3 bucket.",
      fields: [{ key: "key", label: "Object Key", kind: "text", defaultValue: "sample.txt" }]
    }
  ],
  sqs: [
    { id: "get_attributes", label: "Queue Attributes", description: "Read queue attributes from local SQS.", fields: [] },
    {
      id: "send_message",
      label: "Send Message",
      description: "Send a message body to the local queue.",
      fields: [{ key: "message", label: "Message Body", kind: "textarea", defaultValue: '{"event":"sandbox-test"}' }]
    },
    { id: "receive_messages", label: "Receive Messages", description: "Poll up to 10 messages from the queue.", fields: [] },
    {
      id: "delete_message",
      label: "Delete Message",
      description: "Delete a received message by receipt handle.",
      fields: [{ key: "receipt_handle", label: "Receipt Handle", kind: "text", defaultValue: "", placeholder: "Paste receipt handle" }]
    }
  ],
  dynamo_db: [
    { id: "describe_table", label: "Describe Table", description: "Describe table key schema and status.", fields: [] },
    { id: "scan", label: "Scan Items", description: "Scan up to 50 items in the local table.", fields: [] },
    {
      id: "put_item",
      label: "Put Item",
      description: "Write a JSON item to the local DynamoDB table.",
      fields: [{ key: "item", label: "Item JSON", kind: "json", defaultValue: '{"id":"item-1","status":"active"}' }]
    }
  ],
  lambda: [
    { id: "get_function", label: "Function Info", description: "Read local Lambda function configuration.", fields: [] },
    {
      id: "invoke",
      label: "Invoke",
      description: "Invoke the local function with a JSON payload.",
      fields: [{ key: "event", label: "Event JSON", kind: "json", defaultValue: '{"source":"p2a-console","ping":true}' }]
    },
    { id: "get_logs", label: "Function Logs", description: "Filter /aws/lambda/<fn> invocation logs.", fields: [], supportsLivePoll: true }
  ],
  sns: [
    { id: "list_subscriptions", label: "Subscriptions", description: "List subscriptions for the local topic.", fields: [] },
    {
      id: "publish",
      label: "Publish",
      description: "Publish a message to the local SNS topic.",
      fields: [
        { key: "subject", label: "Subject", kind: "text", defaultValue: "prompt2aws sandbox" },
        { key: "message", label: "Message", kind: "textarea", defaultValue: '{"source":"p2a-console"}' }
      ]
    },
    {
      id: "subscribe",
      label: "Subscribe",
      description: "Subscribe an endpoint to the local topic.",
      fields: [
        { key: "protocol", label: "Protocol", kind: "select", defaultValue: "sqs", options: ["sqs", "http", "https", "email", "lambda"] },
        { key: "endpoint", label: "Endpoint", kind: "text", defaultValue: "arn:aws:sqs:us-east-1:000000000000:p2a-sandbox" }
      ]
    }
  ],
  event_bridge: [
    { id: "list_rules", label: "List Rules", description: "List EventBridge rules on the default bus.", fields: [] },
    {
      id: "put_events",
      label: "Put Events",
      description: "Emit a custom event to the local default bus.",
      fields: [
        { key: "source", label: "Source", kind: "text", defaultValue: "p2a.sandbox" },
        { key: "detail_type", label: "Detail Type", kind: "text", defaultValue: "SandboxTestEvent" },
        { key: "detail", label: "Detail JSON", kind: "json", defaultValue: '{"ok":true}' }
      ]
    }
  ],
  api_gateway: [
    { id: "list_apis", label: "List APIs", description: "List REST APIs registered in local API Gateway.", fields: [] },
    {
      id: "get_resources",
      label: "Resources",
      description: "Inspect resources under a REST API.",
      fields: [{ key: "api_id", label: "API ID", kind: "text", defaultValue: "", placeholder: "REST API ID (optional)" }]
    },
    {
      id: "test_invoke",
      label: "Test Invoke",
      description: "Invoke a deployed API Gateway stage route locally.",
      fields: [
        { key: "api_id", label: "API ID", kind: "text", defaultValue: "", placeholder: "REST API ID" },
        { key: "method", label: "Method", kind: "select", defaultValue: "GET", options: ["GET", "POST", "PUT", "DELETE", "PATCH"] },
        { key: "stage", label: "Stage", kind: "text", defaultValue: "dev" },
        { key: "path", label: "Path", kind: "text", defaultValue: "", placeholder: "resource/path" },
        { key: "body", label: "Body JSON", kind: "json", defaultValue: "" }
      ]
    }
  ],
  cloud_watch_logs: [
    { id: "list_groups", label: "Log Groups", description: "List /p2a/ CloudWatch Log Groups.", fields: [] },
    {
      id: "list_streams",
      label: "Log Streams",
      description: "List recent log streams in a log group.",
      fields: [{ key: "log_group", label: "Log Group", kind: "text", defaultValue: "", placeholder: "/p2a/<resource>" }]
    },
    {
      id: "get_events",
      label: "Filter Events",
      description: "Tail events from a log group (supports 2s live poll).",
      fields: [{ key: "log_group", label: "Log Group", kind: "text", defaultValue: "", placeholder: "/p2a/<resource>" }],
      supportsLivePoll: true
    }
  ],
  ssm: [
    {
      id: "get_parameter",
      label: "Get Parameter",
      description: "Read a parameter from local SSM Parameter Store.",
      fields: [{ key: "name", label: "Parameter Name", kind: "text", defaultValue: "", placeholder: "/p2a/<resource>" }]
    },
    {
      id: "put_parameter",
      label: "Put Parameter",
      description: "Write a String parameter to local SSM.",
      fields: [
        { key: "name", label: "Parameter Name", kind: "text", defaultValue: "", placeholder: "/p2a/<resource>" },
        { key: "value", label: "Value", kind: "text", defaultValue: "enabled" }
      ]
    }
  ],
  secrets_manager: [
    { id: "get_secret_value", label: "Metadata (Redacted)", description: "Fetch secret metadata with value redacted.", fields: [] },
    {
      id: "put_secret_value",
      label: "Update Secret",
      description: "Store a secret string (response is always redacted).",
      fields: [{ key: "value", label: "Secret JSON / String", kind: "text", defaultValue: '{"token":"sandbox"}' }]
    }
  ]
};

export function isConsoleCapable(kind?: SandboxServiceKind | null): kind is SandboxServiceKind {
  if (!kind) return false;
  return (CONSOLE_ACTIONS[kind]?.length ?? 0) > 0;
}

export function getConsoleActions(kind: SandboxServiceKind): readonly ConsoleActionDef[] {
  return CONSOLE_ACTIONS[kind] ?? [];
}
