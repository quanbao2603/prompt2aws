//! MiniStack local sandbox (plan, deploy, teardown, interactive console, hybrid simulation)
//! and AWS IAM Identity Center (SSO) facade methods exposed on [`CloudPricingFacade`].

use p2a_ports::ministack_sandbox::{SandboxConsoleRequest, SandboxConsoleResponse};
use p2a_ports::{
    AwsSsoAuthPort, AwsSsoCredentialsGrant, AwsSsoDeviceAuth, AwsSsoPollOutcome, AwsSsoRole,
    AwsSsoStartRequest, CancellationCheck, EphemeralAwsCredentials, PortError,
};
use p2a_schema::ArchitectureDocument;

use super::cloud_pricing::CloudPricingFacade;
use crate::cloud_service::ministack_sandbox_service::{
    deploy_diagram_to_ministack, execute_ministack_console, plan_ministack_resources,
    simulate_hybrid_with_ministack, teardown_diagram_from_ministack, HybridSimulationOutcome,
    HybridSimulationRequest, MiniStackDeployReport, MiniStackPlanReport,
};
use crate::ApplicationError;

impl CloudPricingFacade<'_> {
    pub fn has_ministack_sandbox(&self) -> bool {
        self.ministack_sandbox.is_some()
    }

    pub fn plan_ministack_sandbox(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
    ) -> Result<MiniStackPlanReport, ApplicationError> {
        let snap = self.catalog.snapshot();
        plan_ministack_resources(doc, page_id, &snap)
    }

    pub async fn deploy_ministack_sandbox(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        endpoint: &str,
        region: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<MiniStackDeployReport, ApplicationError> {
        let port = self.ministack_sandbox.ok_or_else(|| {
            ApplicationError::Port(PortError::capability_disabled(
                "MiniStack local sandbox capability is disabled in read-only mode",
            ))
        })?;
        let snap = self.catalog.snapshot();
        deploy_diagram_to_ministack(doc, page_id, endpoint, region, &snap, port.as_ref(), cancel)
            .await
    }

    pub async fn teardown_ministack_sandbox(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        endpoint: &str,
        region: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<MiniStackDeployReport, ApplicationError> {
        let port = self.ministack_sandbox.ok_or_else(|| {
            ApplicationError::Port(PortError::capability_disabled(
                "MiniStack local sandbox capability is disabled in read-only mode",
            ))
        })?;
        let snap = self.catalog.snapshot();
        teardown_diagram_from_ministack(
            doc,
            page_id,
            endpoint,
            region,
            &snap,
            port.as_ref(),
            cancel,
        )
        .await
    }

    pub async fn execute_ministack_console(
        &self,
        req: &SandboxConsoleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<SandboxConsoleResponse, ApplicationError> {
        let port = self.ministack_sandbox.ok_or_else(|| {
            ApplicationError::Port(PortError::capability_disabled(
                "MiniStack local sandbox capability is disabled in read-only mode",
            ))
        })?;
        execute_ministack_console(req, port.as_ref(), cancel).await
    }

    pub async fn simulate_hybrid_with_ministack(
        &self,
        doc: &ArchitectureDocument,
        req: &HybridSimulationRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<HybridSimulationOutcome, ApplicationError> {
        let port = self.ministack_sandbox.ok_or_else(|| {
            ApplicationError::Port(PortError::capability_disabled(
                "MiniStack local sandbox capability is disabled in read-only mode",
            ))
        })?;
        let snap = self.catalog.snapshot();
        simulate_hybrid_with_ministack(
            doc,
            req,
            &snap,
            self.simulation.as_ref(),
            port.as_ref(),
            cancel,
        )
        .await
    }

    fn require_aws_sso(&self) -> Result<&dyn AwsSsoAuthPort, ApplicationError> {
        let Some(port) = self.aws_sso_auth else {
            return Err(ApplicationError::Port(PortError::not_supported(
                "AWS SSO login requires compiling with `--features aws-live`",
            )));
        };
        if !port.is_available() {
            return Err(ApplicationError::Port(PortError::not_supported(
                "AWS SSO auth port is unavailable",
            )));
        }
        Ok(port.as_ref())
    }

    pub fn has_aws_sso(&self) -> bool {
        self.aws_sso_auth.is_some_and(|port| port.is_available())
    }

    pub async fn start_aws_sso(
        &self,
        req: AwsSsoStartRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AwsSsoDeviceAuth, ApplicationError> {
        let port = self.require_aws_sso()?;
        port.start_device_auth(req, cancel)
            .await
            .map_err(ApplicationError::Port)
    }

    pub async fn poll_aws_sso(
        &self,
        device_session_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<AwsSsoPollOutcome, ApplicationError> {
        let port = self.require_aws_sso()?;
        port.poll_device_auth(device_session_id, cancel)
            .await
            .map_err(ApplicationError::Port)
    }

    pub async fn list_aws_sso_roles(
        &self,
        device_session_id: &str,
        account_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<Vec<AwsSsoRole>, ApplicationError> {
        let port = self.require_aws_sso()?;
        port.list_account_roles(device_session_id, account_id, cancel)
            .await
            .map_err(ApplicationError::Port)
    }

    pub async fn assume_aws_sso_role(
        &self,
        device_session_id: &str,
        account_id: &str,
        role_name: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<AwsSsoCredentialsGrant, ApplicationError> {
        let port = self.require_aws_sso()?;
        port.assume_role_credentials(device_session_id, account_id, role_name, cancel)
            .await
            .map_err(ApplicationError::Port)
    }

    pub fn resolve_aws_sso_credentials(
        &self,
        aws_session_id: &str,
    ) -> Result<EphemeralAwsCredentials, ApplicationError> {
        let port = self.require_aws_sso()?;
        port.resolve_session_credentials(aws_session_id)
            .map_err(ApplicationError::Port)
    }

    pub fn clear_aws_sso_session(&self, session_id: &str) {
        if let Some(port) = self.aws_sso_auth {
            port.clear_session(session_id);
        }
    }
}
