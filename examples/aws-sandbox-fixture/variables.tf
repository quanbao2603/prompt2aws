variable "aws_region" {
  description = "AWS region for the ephemeral sandbox discovery fixture."
  type        = string
  default     = "us-east-1"
}

variable "aws_profile" {
  description = "Optional AWS CLI profile name for Terraform provisioning (null uses ambient env/SSO credentials)."
  type        = string
  default     = null
  nullable    = true
}

variable "name_prefix" {
  description = "Unique lowercase prefix applied to all ephemeral sandbox resources."
  type        = string
  default     = "p2a-sandbox"

  validation {
    condition     = can(regex("^[a-z0-9-]{3,24}$", var.name_prefix))
    error_message = "name_prefix must match ^[a-z0-9-]{3,24}$."
  }
}

variable "owner" {
  description = "Account owner / operator identifier recorded in resource tags."
  type        = string
  default     = "sandbox-operator"
}

variable "ttl_hours" {
  description = "Intended maximum lifetime (hours) before mandatory terraform destroy."
  type        = number
  default     = 4

  validation {
    condition     = var.ttl_hours >= 1 && var.ttl_hours <= 72
    error_message = "ttl_hours must be between 1 and 72."
  }
}
