import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { enableE2eOfflineMockModel } from "./aiMockHelper";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..", "..", "..");
const sampleYamlFixture = path.join(repoRoot, "fixtures", "schema", "shorthand-single-page.p2a.yaml");

test.describe("prompt2aws Local Web Canvas Production E2E (P0.2)", () => {
  test("empty DB bootstrap -> blank canvas resize -> appearance switcher -> example auto-reset -> drag pin & subtitle persistence", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    // 1. Open server on fresh empty DB.
    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    await expect(page.locator("main[aria-label='Architecture Workspace']")).toBeVisible();

    // Assert zero browser storage usage (localStorage & sessionStorage stay completely empty).
    const storageCounts = await page.evaluate(() => ({
      local: window.localStorage.length,
      session: window.sessionStorage.length
    }));
    expect(storageCounts).toEqual({ local: 0, session: 0 });

    // 1b. Create New Blank Canvas (`my_aws_architecture`) -> resize AWS Cloud container -> verify enlarged size persists across reload!
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /\+ New Blank Canvas/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Created blank project");
    const blankCloud = page.locator(".react-flow__node-awsContainer").first();
    await expect(blankCloud).toHaveCount(1);
    const initialCssSize = await blankCloud.evaluate((el) => ({
      w: parseFloat(getComputedStyle(el).width),
      h: parseFloat(getComputedStyle(el).height)
    }));
    await blankCloud.locator(".p2a-container-drag-handle").click();
    const resizeHandle = blankCloud.locator(".react-flow__resize-control.handle.bottom.right");
    await expect(resizeHandle).toBeVisible();
    const handleBox = await resizeHandle.boundingBox();
    expect(handleBox).not.toBeNull();
    if (handleBox) {
      await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(handleBox.x + 220, handleBox.y + 140, { steps: 8 });
      await page.mouse.up();
    }
    await expect(page.getByTestId("status-banner")).toContainText("Saved position for");
    await page.reload();
    await expect(page.locator("header")).toBeVisible();
    await expect(page.locator(".react-flow__node-awsContainer")).toHaveCount(1);
    const persistedCssSize = await page
      .locator(".react-flow__node-awsContainer")
      .first()
      .evaluate((el) => ({
        w: parseFloat(getComputedStyle(el).width),
        h: parseFloat(getComputedStyle(el).height)
      }));
    expect(persistedCssSize.w).toBeGreaterThan(initialCssSize.w + 40);
    expect(persistedCssSize.h).toBeGreaterThan(initialCssSize.h + 20);

    // 1c. Verify Appearance 3-mode switcher (Light = bright #f8fafc, Dark = deep blue #061124, System = navy blue #0b1a30).
    await page.getByTestId("dock-tools").click();
    await page.getByRole("radio", { name: /^Light$/ }).click();
    const lightBg = await page
      .locator(".react-flow__background")
      .evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(lightBg).toBe("rgb(248, 250, 252)");
    await page.getByRole("radio", { name: /^Dark$/ }).click();
    const darkBg = await page
      .locator(".react-flow__background")
      .evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(darkBg).toBe("rgb(6, 17, 36)");
    await page.getByRole("radio", { name: /^System$/ }).click();
    await page.keyboard.press("Escape");

    // 2. Load AWS Example ("AWS Workload (VPC + ALB + ECS + RDS)").
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /AWS Workload \(VPC \+ ALB \+ ECS \+ RDS\)/i }).click();

    await expect(page.getByTestId("status-banner")).toContainText("Loaded AWS example");
    const main = page.locator("main[aria-label='Architecture Workspace']");
    const awsNodes = page.locator(".react-flow__node-awsService");
    await expect(awsNodes.first()).toBeVisible();
    const exampleNodeId = await awsNodes.first().getAttribute("data-id");
    expect(exampleNodeId).toBeTruthy();

    // 2b. Delete a node in the Example -> reload -> verify Example AUTO-RESETS cleanly back to pristine state!
    await page.locator(`.react-flow__node[data-id='${exampleNodeId}']`).click({ force: true });
    await page.keyboard.press("Delete");
    await expect(page.getByTestId("status-banner")).toContainText(`Deleted node "${exampleNodeId}"`);
    await expect(page.locator(`.react-flow__node[data-id='${exampleNodeId}']`)).toHaveCount(0);

    await page.reload();
    await expect(page.getByTestId("status-banner")).toContainText("Reset AWS example");
    await expect(page.locator(`.react-flow__node[data-id='${exampleNodeId}']`)).toHaveCount(1);

    // 2c. Click "Save Copy" to create a persistent User Project (all edits survive reload).
    await page.getByRole("button", { name: /Save Copy/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Saved persistent copy");

    // Verify rendered edges use Rust-authoritative EdgeRoute.points (`data-route-source="rust"`).
    await expect(page.locator("[data-route-source='rust']").first()).toBeVisible();

    const initialTopoFp = await main.getAttribute("data-topology-fingerprint");
    const initialRev = Number(await main.getAttribute("data-document-revision"));
    expect(initialTopoFp).toBeTruthy();
    expect(initialRev).toBeGreaterThanOrEqual(0);

    await expect(awsNodes.first()).toBeVisible();
    const firstNode = awsNodes.first();
    const draggedNodeId = await firstNode.getAttribute("data-id");
    const secondNodeId = await awsNodes.nth(1).getAttribute("data-id");
    expect(draggedNodeId).toBeTruthy();
    expect(secondNodeId).toBeTruthy();

    // 3. Drag a node -> verify topology fingerprint is UNCHANGED, dotted background viewport stays LOCKED, & pin persists.
    const vpLocator = page.locator(".react-flow__viewport");
    const transformBeforeNodeDrag = await vpLocator.getAttribute("style");
    const boxBefore = await firstNode.boundingBox();
    expect(boxBefore).not.toBeNull();
    if (boxBefore) {
      await page.mouse.move(boxBefore.x + boxBefore.width / 2, boxBefore.y + boxBefore.height / 2);
      await page.mouse.down();
      await page.mouse.move(boxBefore.x + boxBefore.width / 2 + 80, boxBefore.y + boxBefore.height / 2 + 45, {
        steps: 8
      });
      await page.mouse.up();
    }

    await expect(page.getByTestId("status-banner")).toContainText("Saved position for");
    const transformAfterNodeDrag = await vpLocator.getAttribute("style");
    expect(transformAfterNodeDrag).toBe(transformBeforeNodeDrag);
    const topoFpAfterDrag = await main.getAttribute("data-topology-fingerprint");
    const revAfterDrag = Number(await main.getAttribute("data-document-revision"));
    expect(topoFpAfterDrag).toBe(initialTopoFp);
    expect(revAfterDrag).toBeGreaterThan(initialRev);

    // 3b. Verify Ctrl + Left-drag pans the entire viewport smoothly without any floating toolbar.
    const transformBeforePan = await vpLocator.getAttribute("style");
    const canvasBox = await page.getByTestId("architecture-canvas").boundingBox();
    expect(canvasBox).not.toBeNull();
    if (canvasBox) {
      await page.keyboard.down("Control");
      await page.mouse.move(canvasBox.x + 120, canvasBox.y + 120);
      await page.mouse.down();
      await page.mouse.move(canvasBox.x + 200, canvasBox.y + 170, { steps: 5 });
      await page.mouse.up();
      await page.keyboard.up("Control");
    }
    const transformAfterPan = await vpLocator.getAttribute("style");
    expect(transformAfterPan).not.toBe(transformBeforePan);

    // 4. Reload browser on User Project and confirm pinned node remains persisted in canonical document layout_overrides.
    await page.reload();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    const revAfterReload = Number(await main.getAttribute("data-document-revision"));
    expect(revAfterReload).toBe(revAfterDrag);
    const topoFpAfterReload = await main.getAttribute("data-topology-fingerprint");
    expect(topoFpAfterReload).toBe(initialTopoFp);

    // Click the dragged node via React Flow -> set Subtitle -> clear Subtitle WITHOUT clicking Save -> drag -> reload ->
    // verify cleared Subtitle stays EMPTY (never reverts) and position persists cleanly without any PIN/Unpin UI!
    await page.locator(`.react-flow__node[data-id='${draggedNodeId}']`).click({ force: true });
    await expect(page.getByLabel("Parent Container")).toBeVisible();
    await expect(page.getByRole("button", { name: /Unpin/i })).toHaveCount(0);

    const subInput = page.getByLabel("Subtitle");
    await subInput.fill("Hello");
    await subInput.blur();
    await expect(page.getByTestId("status-banner")).toContainText(`Saved changes to "${draggedNodeId}"`);

    // Now clear Subtitle and immediately drag the node (auto-save on blur + serialized write queue).
    await subInput.fill("");
    const nodeBoxForDrag = await page.locator(`.react-flow__node[data-id='${draggedNodeId}']`).boundingBox();
    expect(nodeBoxForDrag).not.toBeNull();
    if (nodeBoxForDrag) {
      await page.mouse.move(nodeBoxForDrag.x + nodeBoxForDrag.width / 2, nodeBoxForDrag.y + nodeBoxForDrag.height / 2);
      await page.mouse.down();
      await page.mouse.move(nodeBoxForDrag.x + nodeBoxForDrag.width / 2 + 40, nodeBoxForDrag.y + nodeBoxForDrag.height / 2 + 25, {
        steps: 6
      });
      await page.mouse.up();
    }
    await expect(page.getByTestId("status-banner")).toContainText(`Saved position for "${draggedNodeId}"`);

    await page.reload();
    await expect(page.locator(`.react-flow__node[data-id='${draggedNodeId}']`)).toBeVisible();
    await page.locator(`.react-flow__node[data-id='${draggedNodeId}']`).click({ force: true });
    await expect(page.getByLabel("Subtitle")).toHaveValue("");
    expect(pageErrors).toEqual([]);

    const finalStorage = await page.evaluate(() => ({
      local: window.localStorage.length,
      session: window.sessionStorage.length
    }));
    expect(finalStorage).toEqual({ local: 0, session: 0 });
  });

  test("catalog groups & services -> quick-connect & drag-connect -> auto-layout -> atomic undo/pin -> delete persists across reload", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);
    const main = page.locator("main[aria-label='Architecture Workspace']");
    const awsNodes = page.locator(".react-flow__node-awsService");
    await expect(awsNodes.first()).toBeVisible();
    const draggedNodeId = await awsNodes.first().getAttribute("data-id");
    const secondNodeId = await awsNodes.nth(1).getAttribute("data-id");
    expect(draggedNodeId).toBeTruthy();
    expect(secondNodeId).toBeTruthy();

    // 4b. Open floating AWS Catalog via compact left dock, switch to Groups filter, and add Public Subnet (`op: add_container`).
    const containerCountBefore = await page.locator(".react-flow__node-awsContainer").count();
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByRole("button", { name: /^Groups$/ }).click();
    await page.getByRole("button", { name: "Add Public Subnet to canvas" }).click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS container "Public Subnet" (public_subnet)');
    await expect(page.locator(".react-flow__node-awsContainer")).toHaveCount(containerCountBefore + 1);

    // Switch to Services filter and add AWS Amplify -> verify the newly created node (`aws_amplify_1`)
    // spawns centered in the visible canvas regardless of zoom/pan (never off in a corner).
    await page.getByRole("button", { name: /^Services$/ }).click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Amplify");
    await page.getByRole("button", { name: /Add AWS Amplify to canvas/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS service "AWS Amplify"');
    const addedAmplifyBox = await page
      .locator(".react-flow__node[data-id='aws_amplify_1']")
      .boundingBox();
    const canvasViewportBox = await page.getByTestId("architecture-canvas").boundingBox();
    expect(addedAmplifyBox).not.toBeNull();
    expect(canvasViewportBox).not.toBeNull();
    if (addedAmplifyBox && canvasViewportBox) {
      const nodeCenterX = addedAmplifyBox.x + addedAmplifyBox.width / 2;
      const nodeCenterY = addedAmplifyBox.y + addedAmplifyBox.height / 2;
      const vpCenterX = canvasViewportBox.x + canvasViewportBox.width / 2;
      const vpCenterY = canvasViewportBox.y + canvasViewportBox.height / 2;
      expect(Math.abs(nodeCenterX - vpCenterX)).toBeLessThan(60);
      expect(Math.abs(nodeCenterY - vpCenterY)).toBeLessThan(60);
    }
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();

    // Click a container header to select it (showing resize handles) and verify it NEVER elevates above AWS service icons.
    await page.locator(".react-flow__node-awsContainer .p2a-container-drag-handle").first().click({ force: true });
    const selectedContainerZ = await page
      .locator(".react-flow__node-awsContainer.selected")
      .first()
      .evaluate((el) => Number(getComputedStyle(el).zIndex || "0"));
    const serviceZ = await page
      .locator(".react-flow__node-awsService")
      .first()
      .evaluate((el) => Number(getComputedStyle(el).zIndex || "0"));
    expect(selectedContainerZ).toBeLessThan(serviceZ);

    // 4c. Hover a service node -> verify hover info tooltip & 4 '+' quick-connect handles appear without clicking ->
    // click right '+' -> pick a service from the 3-column grid -> verify new connected node + edge are created!
    const nodesBeforeQuickConnect = await page.locator(".react-flow__node-awsService").count();
    const edgesBeforeQuickConnect = await page.locator(".react-flow__edge").count();
    const hoverTarget = page.locator(`.react-flow__node[data-id='${draggedNodeId}']`);
    await hoverTarget.hover({ force: true });
    await expect(hoverTarget.getByTestId("service-hover-tooltip")).toBeVisible();
    await expect(hoverTarget.locator("[data-quick-connect]")).toHaveCount(4);
    await hoverTarget.locator("[data-quick-connect='right']").click({ force: true });
    const picker = page.getByTestId("quick-connect-picker");
    await expect(picker).toBeVisible();
    await picker.getByLabel("Search service to connect").fill("Lambda");
    await picker.getByRole("button", { name: /Lambda/i }).first().click();
    await expect(page.getByTestId("status-banner")).toContainText("Connected");
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(nodesBeforeQuickConnect + 1);
    await expect(page.locator(".react-flow__edge")).toHaveCount(edgesBeforeQuickConnect + 1);

    // 4d. Press-and-drag from existing icon A's '+' handle to existing icon B's '+' handle -> connects them with an edge!
    const edgesBeforeDragConnect = await page.locator(".react-flow__edge").count();
    const srcConnectNode = page.locator(".react-flow__node[data-id='aws_amplify_1']");
    const tgtConnectNode = page.locator(`.react-flow__node[data-id='${draggedNodeId}']`);
    await srcConnectNode.hover({ force: true });
    const srcHandleBox = await srcConnectNode.locator("[data-quick-connect='right']").boundingBox();
    const tgtHandleBox = await tgtConnectNode.locator("[data-quick-connect='left']").boundingBox();
    expect(srcHandleBox).not.toBeNull();
    expect(tgtHandleBox).not.toBeNull();
    if (srcHandleBox && tgtHandleBox) {
      await page.mouse.move(srcHandleBox.x + srcHandleBox.width / 2, srcHandleBox.y + srcHandleBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(tgtHandleBox.x + tgtHandleBox.width / 2, tgtHandleBox.y + tgtHandleBox.height / 2, {
        steps: 10
      });
      await page.mouse.up();
    }
    await expect(page.locator(".react-flow__edge")).toHaveCount(edgesBeforeDragConnect + 1);
    await expect(page.getByTestId("quick-connect-picker")).toHaveCount(0);

    // 4e. Open Canvas Tools -> Auto Layout -> standardizes diagram via Rust p2a-layout cleanly.
    const nodesBeforeAutoLayout = await page.locator(".react-flow__node-awsService").count();
    await page.getByTestId("dock-tools").click();
    await page.getByTestId("dock-auto-layout").click();
    await expect(page.getByTestId("status-banner")).toContainText("Auto-layout applied");
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(nodesBeforeAutoLayout);

    // 4e-2. Regression test: on an unpinned auto-laid-out diagram (same state as after AI Generate):
    // 1) Adding AWS Lambda from catalog bumps revision by EXACTLY +1 (atomic 1-RPC / 1-version),
    //    and 1-step Undo (Ctrl+Z) removes it cleanly.
    // 2) Re-adding AWS Lambda and dragging it inside unpinned AWS Cloud must NEVER shove AWS Cloud
    //    away (< 15px) AND must keep data-topology-fingerprint unchanged!
    await page.waitForTimeout(100);
    const awsCloudNode = page.locator(".react-flow__node[data-id='aws_cloud']");
    await expect(awsCloudNode).toBeVisible();
    const awsCloudBoxBefore = await awsCloudNode.boundingBox();
    expect(awsCloudBoxBefore).not.toBeNull();

    const revBeforeLambdaAdd = Number(await main.getAttribute("data-document-revision"));
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByRole("button", { name: /^Services$/ }).click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Lambda");
    await page.getByRole("button", { name: /Add AWS Lambda to canvas/i }).first().click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS service "AWS Lambda"');
    const revAfterLambdaAdd = Number(await main.getAttribute("data-document-revision"));
    expect(revAfterLambdaAdd).toBe(revBeforeLambdaAdd + 1);

    const firstAddedLambdaId = await page
      .locator(".react-flow__node-awsService.selected")
      .first()
      .getAttribute("data-id");
    expect(firstAddedLambdaId).toBeTruthy();

    // Close catalog, blur any input, and verify 1-step Undo (Ctrl+Z) removes AWS Lambda cleanly!
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.locator(".react-flow__pane").click({ position: { x: 12, y: 12 }, force: true });
    await page.keyboard.press("Control+z");
    await expect(page.getByTestId("status-banner")).toContainText(/Undid|Restored/i);
    await expect(page.locator(`.react-flow__node[data-id='${firstAddedLambdaId}']`)).toHaveCount(0);

    // Re-add AWS Lambda (again +1 revision) and drag it inside unpinned aws_cloud.
    const revBeforeReadd = Number(await main.getAttribute("data-document-revision"));
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByRole("button", { name: /^Services$/ }).click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Lambda");
    await page.getByRole("button", { name: /Add AWS Lambda to canvas/i }).first().click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS service "AWS Lambda"');
    expect(Number(await main.getAttribute("data-document-revision"))).toBe(revBeforeReadd + 1);
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();

    const awsCloudBoxAfterAdd = await awsCloudNode.boundingBox();
    expect(awsCloudBoxAfterAdd).not.toBeNull();
    if (awsCloudBoxBefore && awsCloudBoxAfterAdd) {
      expect(Math.abs(awsCloudBoxAfterAdd.x - awsCloudBoxBefore.x)).toBeLessThan(15);
      expect(Math.abs(awsCloudBoxAfterAdd.y - awsCloudBoxBefore.y)).toBeLessThan(15);
    }

    const addedLambdaNode = page.locator(".react-flow__node-awsService.selected").first();
    const addedLambdaId = await addedLambdaNode.getAttribute("data-id");
    expect(addedLambdaId).toBeTruthy();
    const topoFpBeforeLambdaDrag = await main.getAttribute("data-topology-fingerprint");
    const lambdaBox = await addedLambdaNode.boundingBox();
    expect(lambdaBox).not.toBeNull();
    // Drag to a clear root spot outside every container so parent stays null (pure position pin, zero topology change).
    const clearPoint = await page.evaluate(() => {
      const flow = document.querySelector(".react-flow")?.getBoundingClientRect();
      const boxes = Array.from(document.querySelectorAll(".react-flow__node-awsContainer")).map((el) =>
        el.getBoundingClientRect()
      );
      if (!flow) return { x: 140, y: 120 };
      const insideAny = (x: number, y: number) =>
        boxes.some((b) => x >= b.left - 4 && x <= b.right + 4 && y >= b.top - 4 && y <= b.bottom + 4);
      for (let y = flow.top + 64; y < flow.bottom - 64; y += 24) {
        for (let x = flow.left + 76; x < flow.right - 64; x += 24) {
          if (!insideAny(x, y)) return { x: Math.round(x), y: Math.round(y) };
        }
      }
      return { x: Math.round(flow.left + 76), y: Math.round(flow.top + 64) };
    });
    if (lambdaBox) {
      await page.mouse.move(lambdaBox.x + lambdaBox.width / 2, lambdaBox.y + lambdaBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(clearPoint.x, clearPoint.y, { steps: 8 });
      await page.mouse.up();
    }
    await expect(page.getByTestId("status-banner")).toContainText(`Saved position for "${addedLambdaId}"`);

    const awsCloudBoxAfterDrag = await awsCloudNode.boundingBox();
    expect(awsCloudBoxAfterDrag).not.toBeNull();
    if (awsCloudBoxBefore && awsCloudBoxAfterDrag) {
      expect(Math.abs(awsCloudBoxAfterDrag.x - awsCloudBoxBefore.x)).toBeLessThan(15);
      expect(Math.abs(awsCloudBoxAfterDrag.y - awsCloudBoxBefore.y)).toBeLessThan(15);
    }
    const topoFpAfterLambdaDrag = await main.getAttribute("data-topology-fingerprint");
    expect(topoFpAfterLambdaDrag).toBe(topoFpBeforeLambdaDrag);

    // 4c. Delete a node using keyboard Delete key on User Project -> verify deletion persists across page reload!
    await page.locator(`.react-flow__node[data-id='${secondNodeId}']`).click({ force: true });
    await page.keyboard.press("Delete");
    await expect(page.getByTestId("status-banner")).toContainText(`Deleted node "${secondNodeId}"`);
    await page.reload();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    await expect(page.locator(`.react-flow__node[data-id='${secondNodeId}']`)).toHaveCount(0);
    await expect(page.locator(".react-flow__node-awsContainer")).toHaveCount(containerCountBefore + 1);
    expect(pageErrors).toEqual([]);
  });

  test("AI Architect drawer -> models CRUD -> patch preview/commit -> vision generate/discard -> exports -> YAML import -> lazy workbench tabs -> A11y", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    // 4f. Verify standalone dock-models button and inline AI drawer Models button are gone;
    // open AI Architect on the LEFT drawer and dedicated API Keys modal from header.
    await expect(page.getByTestId("dock-models")).toHaveCount(0);
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-ai").click();
    const aiDrawer = page.getByTestId("ai-assistant-drawer");
    await expect(aiDrawer).toBeVisible();
    await expect(aiDrawer.getByTestId("ai-open-models-btn")).toHaveCount(0);
    const aiDrawerBox = await aiDrawer.boundingBox();
    const viewport = page.viewportSize();
    expect(aiDrawerBox).not.toBeNull();
    expect(viewport).not.toBeNull();
    if (aiDrawerBox && viewport) {
      expect(aiDrawerBox.x).toBeLessThan(viewport.width / 2);
      expect(aiDrawerBox.x + aiDrawerBox.width / 2).toBeLessThan(viewport.width / 2);
    }

    await page.getByTestId("header-ai-models-btn").click();
    const modelsModal = page.getByTestId("ai-models-modal");
    const modelsSidebar = modelsModal.getByTestId("ai-models-sidebar");
    await expect(modelsSidebar).toBeVisible();
    await expect(modelsSidebar.getByText("Configured Models (0)")).toBeVisible();
    await expect(modelsSidebar.getByTestId("configured-models-empty")).toBeVisible();
    await expect(modelsSidebar.getByTestId("model-card-builtin-mock")).toHaveCount(0);
    await expect(modelsSidebar.getByTestId("model-card-builtin-ollama")).toHaveCount(0);
    await expect(modelsSidebar.getByTestId("restore-builtin-models-btn")).toHaveCount(0);
    const providerSelect = modelsSidebar.getByLabel("Provider");
    await expect(providerSelect.locator("optgroup[label='Custom'] option")).toHaveText([
      "OpenAI Compatible",
      "Anthropic Compatible"
    ]);
    await providerSelect.selectOption("Anthropic Compatible");
    await modelsSidebar.getByLabel("API Key", { exact: true }).fill("sk-ant-e2e-ram-only");
    await modelsSidebar.getByTestId("model-form-submit").click();
    const addedModelCard = modelsSidebar.locator("[data-testid^='session-model-']").first();
    await expect(addedModelCard).toBeVisible();
    await expect(addedModelCard).toContainText("claude-3-7-sonnet-20250219");

    // Close API Keys modal -> verify new custom model is selected inside the AI Architect drawer
    // and NO built-in mock/ollama options exist.
    await modelsSidebar.getByTestId("ai-models-close-btn").click();
    await expect(modelsModal).toHaveCount(0);
    const aiModelSelect = aiDrawer.getByTestId("ai-model-select");
    await expect(aiModelSelect).toBeVisible();
    await expect(page.getByLabel("AI Provider")).toHaveCount(0);
    await expect(aiModelSelect.locator("option[value='builtin:mock']")).toHaveCount(0);
    await expect(aiModelSelect.locator("option[value='builtin:ollama']")).toHaveCount(0);
    await expect(aiModelSelect).toContainText("claude-3-7-sonnet-20250219 · Anthropic Compatible");
    const selectedOptionText = await aiModelSelect.evaluate((el) => {
      const select = el as HTMLSelectElement;
      return select.options[select.selectedIndex]?.textContent ?? "";
    });
    expect(selectedOptionText).toContain("claude-3-7-sonnet-20250219");

    // Reopen API Keys modal, delete the test custom model -> empty state & submit disabled.
    await page.getByTestId("header-ai-models-btn").click();
    const modelsSidebarAgain = page.getByTestId("ai-models-modal").getByTestId("ai-models-sidebar");
    await expect(modelsSidebarAgain).toBeVisible();
    await modelsSidebarAgain
      .getByRole("button", { name: /Delete claude-3-7-sonnet-20250219/i })
      .click();
    await expect(modelsSidebarAgain.locator("[data-testid^='session-model-']")).toHaveCount(0);
    await expect(modelsSidebarAgain.getByTestId("model-form-message")).toContainText(
      'Removed "claude-3-7-sonnet-20250219"'
    );
    await expect(modelsSidebarAgain.getByText("Configured Models (0)")).toBeVisible();
    await expect(modelsSidebarAgain.getByTestId("configured-models-empty")).toBeVisible();
    await modelsSidebarAgain.getByTestId("ai-models-close-btn").click();
    await expect(aiDrawer.getByTestId("ai-model-select")).toHaveValue("");
    await expect(aiDrawer.getByTestId("ai-model-select").locator("option[value='builtin:mock']")).toHaveCount(0);
    await expect(aiDrawer.getByTestId("ai-model-select").locator("option[value='builtin:ollama']")).toHaveCount(0);
    await expect(aiDrawer.getByRole("button", { name: /Propose Semantic Patch/i })).toBeDisabled();

    // 5. Enable E2E offline mock route and reload to test real backend visual preview overlay -> toggle -> Approve & Commit.
    await enableE2eOfflineMockModel(page);
    await page.reload();
    await expect(page.getByTestId("architecture-canvas")).toBeVisible();
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-ai").click();
    await expect(aiDrawer).toBeVisible();
    await expect(aiDrawer.getByTestId("ai-model-select")).toHaveValue("profile:e2e_mock");
    await page.getByLabel("AI Prompt").fill("Add CloudFront CDN in front of ALB");
    await page.getByRole("button", { name: /Propose Semantic Patch/i }).click();
    await expect(page.getByTestId("ai-proposal-card")).toBeVisible();
    const previewBanner = page.getByTestId("canvas-preview-banner");
    await expect(previewBanner).toBeVisible();
    await expect(previewBanner).toContainText("AI Preview Mode — Not committed yet");
    await expect(page.locator("[data-preview-badge='added']").first()).toBeVisible();

    // Toggle visual preview OFF -> banner hides, then toggle ON -> banner reappears.
    await page.getByTestId("toggle-visual-preview").click();
    await expect(previewBanner).toHaveCount(0);
    await page.getByTestId("toggle-visual-preview").click();
    await expect(previewBanner).toBeVisible();

    // Commit directly from the floating canvas preview overlay banner.
    await previewBanner.getByRole("button", { name: /Approve & Commit/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Approved & committed AI proposal");
    await expect(previewBanner).toHaveCount(0);

    // 5b. Vision Image-to-Architecture preview via auto-intent on Propose -> Discard snaps back cleanly.
    const tinyPng = Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
      "base64"
    );
    await page.getByTestId("ai-image-input").setInputFiles({
      name: "diagram.png",
      mimeType: "image/png",
      buffer: tinyPng
    });
    await expect(page.getByText("diagram.png")).toBeVisible();
    await page.getByRole("button", { name: /Propose Semantic Patch/i }).click();
    await expect(previewBanner).toBeVisible();
    await expect(aiDrawer.getByTestId("proposal-intent-badge")).toContainText("New Canvas");
    await expect(page.locator("[data-preview-badge='added']").first()).toBeVisible();
    const drawerRect = await aiDrawer.boundingBox();
    const bannerRect = await previewBanner.boundingBox();
    const discardRect = await previewBanner.getByRole("button", { name: /^Discard$/i }).boundingBox();
    expect(drawerRect).not.toBeNull();
    expect(bannerRect).not.toBeNull();
    expect(discardRect).not.toBeNull();
    if (drawerRect && bannerRect && discardRect) {
      expect(bannerRect.x).toBeGreaterThanOrEqual(drawerRect.x + drawerRect.width);
      expect(discardRect.x).toBeGreaterThanOrEqual(drawerRect.x + drawerRect.width);
    }
    await previewBanner.getByRole("button", { name: /^Discard$/i }).click();
    await expect(previewBanner).toHaveCount(0);
    await aiDrawer.getByRole("button", { name: /Close AI Architect panel/i }).click();
    await expect(aiDrawer).toHaveCount(0);

    // 6. Export SVG and Draw.io and assert real downloaded files contain valid content.
    await page.getByRole("button", { name: /Export/i }).click();
    const svgDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /Download SVG/i }).click();
    const svgDownload = await svgDownloadPromise;
    expect(svgDownload.suggestedFilename()).toMatch(/\.svg$/);
    const svgPath = await svgDownload.path();
    expect(svgPath).toBeTruthy();
    if (svgPath) {
      const svgText = fs.readFileSync(svgPath, "utf8");
      expect(svgText).toContain("<svg");
      expect(svgText).not.toContain("<foreignObject");
    }

    await page.getByRole("button", { name: /Export/i }).click();
    const drawioDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: "Download Draw.io (.drawio)", exact: true }).click();
    const drawioDownload = await drawioDownloadPromise;
    expect(drawioDownload.suggestedFilename()).toMatch(/\.drawio$/);
    const drawioPath = await drawioDownload.path();
    expect(drawioPath).toBeTruthy();
    if (drawioPath) {
      const xmlText = fs.readFileSync(drawioPath, "utf8");
      expect(xmlText).toContain("<mxfile");
    }

    await page.getByRole("button", { name: /Export/i }).click();
    const drawioXmlDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: "Download Draw.io XML (.drawio.xml)", exact: true }).click();
    const drawioXmlDownload = await drawioXmlDownloadPromise;
    expect(drawioXmlDownload.suggestedFilename()).toMatch(/\.drawio\.xml$/);
    const drawioXmlPath = await drawioXmlDownload.path();
    expect(drawioXmlPath).toBeTruthy();
    if (drawioXmlPath) {
      const xmlText = fs.readFileSync(drawioXmlPath, "utf8");
      expect(xmlText).toContain("<mxfile");
    }

    // 7. Import real .p2a.yaml fixture and verify Rust validation + load.
    expect(fs.existsSync(sampleYamlFixture)).toBe(true);
    await page.locator("input[type='file'][accept*='.yaml']").setInputFiles(sampleYamlFixture);
    await expect(page.getByTestId("status-banner")).toContainText("validated with Rust schema");

    // 8. Lazy-loaded Workbench tabs via compact Tools dropdown (Terraform + Pricing + JSON Download).
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Terraform/i }).click();
    await expect(page.getByText(/Terraform HCL Baseline/i)).toBeVisible();

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Pricing/i }).click();
    await expect(page.getByText(/Offline Monthly AWS Cost Estimate/i)).toBeVisible();
    const pricingDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /Download Report JSON/i }).click();
    const pricingDownload = await pricingDownloadPromise;
    expect(pricingDownload.suggestedFilename()).toMatch(/\.pricing\.json$/);

    // 8b. ECA Workbench tabs: Findings (Well-Architected + Guardrails + Offline HCL) and Drift (Compare Sources).
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await expect(page.getByText(/AWS Well-Architected & Security\/Cost Guardrails/i)).toBeVisible();
    await expect(page.getByText(/Offline HCL Check/i)).toBeVisible();
    await expect(page.getByText(/PASS \(\d+ res\)/)).toBeVisible();

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Drift/i }).click();
    await expect(page.getByText(/Drift Detection & Controlled Bi-Directional Sync/i)).toBeVisible();
    await page.getByRole("button", { name: /Compare Sources/i }).click();
    await expect(page.getByText(/requires_approval=true/i)).toBeVisible();
    await expect(page.getByText(/Stale Candidates \(Protected\): \d+/)).toBeVisible();

    // 9. Accessibility: keyboard Tab focus reaches interactive controls & zero uncaught page errors.
    await page.keyboard.press("Tab");
    const activeTag = await page.evaluate(() => document.activeElement?.tagName ?? "");
    expect(["BUTTON", "SELECT", "INPUT", "TEXTAREA", "A", "DIV"]).toContain(activeTag);
    expect(pageErrors).toEqual([]);

    // Re-confirm zero browser storage after the entire user journey.
    const finalStorage = await page.evaluate(() => ({
      local: window.localStorage.length,
      session: window.sessionStorage.length
    }));
    expect(finalStorage).toEqual({ local: 0, session: 0 });
  });

  async function openSavedAwsExample(page: import("@playwright/test").Page) {
    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /AWS Workload \(VPC \+ ALB \+ ECS \+ RDS\)/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Loaded AWS example");
    await page.getByRole("button", { name: /Save Copy/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Saved persistent copy");
  }

  test("E2E-1 (WA 1-Click Auto-Fix): Preview Fix shows diff + Cost Delta and Approve & Commit resolves finding", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await expect(page.getByText(/AWS Well-Architected & Security\/Cost Guardrails/i)).toBeVisible();
    await expect(page.getByTestId("findings-actionable-empty")).toContainText("No confirmed violations");

    await page.getByTestId("findings-tab-checklist").click();
    await expect(page.locator("[data-testid^='finding-status-badge-']").first()).toHaveText("NEEDS CONFIG");
    await expect(page.locator("[data-testid^='finding-authority-']").first()).toContainText("WA:");

    const firstFixBtn = page.locator("[data-testid^='preview-fix-']").first();
    await expect(firstFixBtn).toBeVisible();
    const fixTestId = await firstFixBtn.getAttribute("data-testid");
    expect(fixTestId).toBeTruthy();

    await firstFixBtn.click();

    const previewBanner = page.getByTestId("canvas-preview-banner");
    await expect(previewBanner).toBeVisible();
    await expect(previewBanner).toContainText("AI Preview Mode — Not committed yet");
    await expect(previewBanner).toContainText(/\$\d+\.\d{2}\/mo/);

    await previewBanner.getByRole("button", { name: /Approve & Commit/i }).click();
    await expect(previewBanner).toHaveCount(0);

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await expect(page.getByText(/AWS Well-Architected & Security\/Cost Guardrails/i)).toBeVisible();
    await page.getByTestId("findings-tab-checklist").click();
    await expect(page.locator("[data-testid^='finding-card-']").first()).toBeVisible();
    if (fixTestId) {
      await expect(page.getByTestId(fixTestId)).toHaveCount(0);
    }
    expect(pageErrors).toEqual([]);
  });

  test("E2E-2 (IaC Starter Switcher): Terraform HCL (no wildcard) -> CloudFormation YAML -> AWS CDK TS", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Terraform/i }).click();
    await expect(page.getByText(/Terraform HCL Baseline/i)).toBeVisible();

    const securityTab = page.getByRole("button", { name: /^security\.tf$/ });
    if ((await securityTab.count()) > 0) {
      await securityTab.click();
    }
    const tfCode = await page.locator("pre").first().innerText();
    expect(tfCode).toMatch(/aws_security_group|aws_iam_policy/);
    expect(tfCode).not.toMatch(/"Action"\s*:\s*"\*"/);
    expect(tfCode).not.toMatch(/"Resource"\s*:\s*"\*"/);

    await page.getByTestId("iac-format-cloudformation").click();
    await expect(page.getByText(/CloudFormation YAML/i)).toBeVisible();
    await expect(page.locator("pre").first()).toContainText("AWSTemplateFormatVersion");

    await page.getByTestId("iac-format-cdk").click();
    await expect(page.getByRole("heading", { name: /AWS CDK TypeScript/i })).toBeVisible();
    await expect(page.locator("pre").first()).toContainText("aws-cdk-lib");

    expect(pageErrors).toEqual([]);
  });

  test("E2E-3 (Multi-Page): create Page 2 -> add node -> switch Page 1 <-> Page 2 -> reload persists", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    const tabsBar = page.getByTestId("page-tabs-bar");
    await expect(tabsBar).toBeVisible();
    await expect(tabsBar.locator("[role='tab']")).toHaveCount(1);

    await page.getByTestId("page-add-btn").click();
    await expect(page.getByTestId("status-banner")).toContainText("Added page");
    await expect(tabsBar.locator("[role='tab']")).toHaveCount(2);

    // Page 2 becomes active (empty); add an AWS Lambda node on Page 2.
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(0);
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByRole("button", { name: /^Services$/ }).click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Lambda");
    await page.getByRole("button", { name: /Add AWS Lambda to canvas/i }).first().click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS service "AWS Lambda"');
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(1);

    // Switch Page 1 <-> Page 2.
    await tabsBar.locator("[role='tab']").nth(0).click();
    await expect(page.locator(".react-flow__node-awsService").nth(1)).toBeVisible();
    await tabsBar.locator("[role='tab']").nth(1).click();
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(1);

    // Reload browser and verify both pages and Page 2's node persist.
    await page.reload();
    await expect(page.getByTestId("page-tabs-bar").locator("[role='tab']")).toHaveCount(2);
    await page.getByTestId("page-tabs-bar").locator("[role='tab']").nth(1).click();
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(1);
    expect(pageErrors).toEqual([]);
  });

  test("E2E-4 (Edge Waypoint + Multi-Select Align + Ctrl+D): route drag preserves topology fingerprint across reload & Ctrl+D duplicates", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    const main = page.locator("main[aria-label='Architecture Workspace']");
    const firstEdge = page.locator(".react-flow__edge").first();
    await expect(firstEdge).toBeVisible();
    const edgeId = await firstEdge.getAttribute("data-id");
    expect(edgeId).toBeTruthy();

    const topoBefore = await main.getAttribute("data-topology-fingerprint");
    const revBefore = Number(await main.getAttribute("data-document-revision"));

    // Select edge by clicking directly on its SVG stroke midpoint and drag its first waypoint handle.
    const clickPoint = await page.evaluate((eid) => {
      const path = document.querySelector(
        `.react-flow__edge[data-id='${eid}'] path.react-flow__edge-path`
      ) as SVGPathElement | null;
      if (!path) return null;
      const len = path.getTotalLength();
      const pt = path.getPointAtLength(len * 0.5);
      const ctm = path.getScreenCTM();
      if (!ctm) return null;
      const screenPt = pt.matrixTransform(ctm);
      return { x: screenPt.x, y: screenPt.y };
    }, edgeId);
    expect(clickPoint).not.toBeNull();
    if (clickPoint) {
      await page.mouse.click(clickPoint.x, clickPoint.y);
    }
    const handle = page.locator(`[data-testid^='edge-waypoint-handle-${edgeId}-']`).first();
    await expect(handle).toBeVisible();
    const handleBox = await handle.boundingBox();
    expect(handleBox).not.toBeNull();
    if (handleBox) {
      await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(handleBox.x + handleBox.width / 2 + 50, handleBox.y + handleBox.height / 2 + 40, {
        steps: 8
      });
      await page.mouse.up();
    }

    await expect(page.getByTestId("status-banner")).toContainText(`Updated route for "${edgeId}"`);
    expect(await main.getAttribute("data-topology-fingerprint")).toBe(topoBefore);
    expect(Number(await main.getAttribute("data-document-revision"))).toBeGreaterThan(revBefore);

    const routePathAfterDrag = await page
      .locator(`.react-flow__edge[data-id='${edgeId}'] path.react-flow__edge-path`)
      .getAttribute("d");
    expect(routePathAfterDrag).toBeTruthy();

    // Reload and verify the routed waypoints persist.
    await page.reload();
    await expect(page.locator(`.react-flow__edge[data-id='${edgeId}']`)).toBeVisible();
    const routePathAfterReload = await page
      .locator(`.react-flow__edge[data-id='${edgeId}'] path.react-flow__edge-path`)
      .getAttribute("d");
    expect(routePathAfterReload).toBe(routePathAfterDrag);

    // Multi-select 2 nodes with Shift+click -> verify SelectionAlignBar appears and aligns without topology change.
    const services = page.locator(".react-flow__node-awsService");
    const countBeforeDup = await services.count();
    expect(countBeforeDup).toBeGreaterThanOrEqual(2);
    await services.nth(0).click({ force: true });
    await page.keyboard.down("Shift");
    await services.nth(1).click({ force: true });
    await page.keyboard.up("Shift");
    const alignBar = page.getByTestId("selection-align-bar");
    await expect(alignBar).toBeVisible();
    await alignBar.getByTestId("align-left").click();
    await expect(main).toHaveAttribute("data-topology-fingerprint", topoBefore ?? "");

    // Single-select a node and press Ctrl+D -> duplicates cleanly.
    await page.locator(".react-flow__pane").click({ position: { x: 12, y: 12 }, force: true });
    await services.nth(0).click({ force: true });
    await page.keyboard.press("Control+d");
    await expect(page.getByTestId("status-banner")).toContainText("Duplicated 1 element(s).");
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(countBeforeDup + 1);
    expect(pageErrors).toEqual([]);
  });

  test("E2E-5 (Persistent Redacted AI Chat History + Zero Browser Storage): SQLite restores redacted chat across reload", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await enableE2eOfflineMockModel(page);
    await openSavedAwsExample(page);

    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-ai").click();
    const aiDrawer = page.getByTestId("ai-assistant-drawer");
    await expect(aiDrawer).toBeVisible();

    const leakedSecret = "sk-proj-e2esecretvalue1234567890abcdef";
    const promptBox = aiDrawer.getByLabel("AI Prompt");
    await promptBox.fill(`Add CloudWatch audit log using key ${leakedSecret}`);
    await aiDrawer.getByRole("button", { name: /Propose Semantic Patch/i }).click();
    await expect(aiDrawer.getByTestId("ai-proposal-card")).toBeVisible();
    await expect(aiDrawer.getByTestId("ai-chat-history")).toBeVisible();

    // Reload browser -> open AI drawer -> verify chat restored from SQLite with secret redacted.
    await page.reload();
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-ai").click();
    const restoredHistory = page.getByTestId("ai-assistant-drawer").getByTestId("ai-chat-history");
    await expect(restoredHistory).toBeVisible();
    await expect(restoredHistory).toContainText("Add CloudWatch audit log");
    const historyText = await restoredHistory.innerText();
    expect(historyText).not.toContain(leakedSecret);

    const storageCounts = await page.evaluate(() => ({
      local: window.localStorage.length,
      session: window.sessionStorage.length
    }));
    expect(storageCounts).toEqual({ local: 0, session: 0 });
    expect(pageErrors).toEqual([]);
  });

  test("E2E-6 (WL-5 Drag-into-Container MoveNodeParent & Quick Search Ctrl+K): drags root node into container and focuses element via Ctrl+K", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);
    const main = page.locator("main[aria-label='Architecture Workspace']");

    // Ensure no container is selected so added AWS Lambda starts at root (parent: null).
    await page.locator(".react-flow__pane").click({ position: { x: 12, y: 12 }, force: true });
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByRole("button", { name: /^Services$/ }).click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Lambda");
    await page.getByRole("button", { name: /Add AWS Lambda to canvas/i }).first().click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS service "AWS Lambda"');
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();

    const movedNode = page.locator(".react-flow__node-awsService.selected").first();
    const movedId = await movedNode.getAttribute("data-id");
    expect(movedId).toBeTruthy();
    const revBeforeMove = Number(await main.getAttribute("data-document-revision"));

    const targetContainer = page.locator(".react-flow__node-awsContainer").first();
    const containerBox = await targetContainer.boundingBox();
    const nodeBox = await movedNode.boundingBox();
    expect(containerBox).not.toBeNull();
    expect(nodeBox).not.toBeNull();
    if (nodeBox && containerBox) {
      await page.mouse.move(nodeBox.x + nodeBox.width / 2, nodeBox.y + nodeBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(containerBox.x + containerBox.width * 0.18, containerBox.y + containerBox.height * 0.25, {
        steps: 8
      });
      await page.mouse.up();
    }
    await expect(page.getByTestId("status-banner")).toContainText(`Moved "${movedId}" into`);
    expect(Number(await main.getAttribute("data-document-revision"))).toBe(revBeforeMove + 1);

    // Clear selection and test Ctrl+K Quick Search -> Enter selects & opens inspector.
    await page.locator(".react-flow__pane").click({ position: { x: 12, y: 12 }, force: true });
    await page.keyboard.press("Control+k");
    const modal = page.getByTestId("quick-search-modal");
    await expect(modal).toBeVisible();
    const searchInput = modal.getByTestId("quick-search-input");
    await searchInput.fill("AWS Lambda");
    await expect(modal.getByTestId(`quick-search-item-${movedId}`)).toBeVisible();
    await page.keyboard.press("Enter");

    await expect(modal).toBeHidden();
    const inspector = page.getByLabel("Properties Inspector Drawer");
    await expect(inspector).toBeVisible();
    await expect(inspector.getByLabel("Label")).toHaveValue("AWS Lambda");
    expect(pageErrors).toEqual([]);
  });

  test("E2E-7 (Wave U9 Diagram Polish): per-edge routing_style, Legend annotation pin/edit, Distribute H, and Export Theme Print B&W", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);
    const main = page.locator("main[aria-label='Architecture Workspace']");
    const topoBefore = await main.getAttribute("data-topology-fingerprint");
    expect(topoBefore).toBeTruthy();

    // 1. U9-1: Select first edge -> switch Route Style to "bezier" -> reload persists without changing topology_fingerprint.
    const firstEdge = page.locator(".react-flow__edge").first();
    await expect(firstEdge).toBeVisible();
    const edgeId = await firstEdge.getAttribute("data-id");
    expect(edgeId).toBeTruthy();
    const edgeMid = await page.evaluate((eid) => {
      const path = document.querySelector(`.react-flow__edge[data-id='${eid}'] path.react-flow__edge-path`) as SVGPathElement | null;
      if (!path) return null;
      const pt = path.getPointAtLength(path.getTotalLength() * 0.5);
      const ctm = path.getScreenCTM();
      if (!ctm) return null;
      const s = pt.matrixTransform(ctm);
      return { x: s.x, y: s.y };
    }, edgeId);
    expect(edgeMid).not.toBeNull();
    if (edgeMid) await page.mouse.click(edgeMid.x, edgeMid.y);

    const routeSelect = page.getByTestId("edge-routing-style-select");
    await expect(routeSelect).toBeVisible();
    await routeSelect.selectOption("bezier");
    await expect(page.getByTestId("status-banner")).toContainText(`Updated route style for "${edgeId}"`);
    await expect(main).toHaveAttribute("data-topology-fingerprint", topoBefore ?? "");
    await expect(page.locator(`.react-flow__edge[data-id='${edgeId}'] [data-routing-style='bezier']`)).toBeVisible();

    await page.reload();
    await expect(page.locator(`.react-flow__edge[data-id='${edgeId}'] [data-routing-style='bezier']`)).toBeVisible();

    // 2. U9-2: Quick-add Legend -> edit multi-line text -> drag pin -> reload persists.
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-add-annotation").click();
    await page.getByTestId("add-annotation-legend").click();
    const legendNode = page.getByTestId("annotation-node-legend_1");
    await expect(legendNode).toBeVisible();
    await expect(legendNode).toHaveAttribute("data-annotation-kind", "legend");

    const textInput = page.getByTestId("annotation-text-input");
    await expect(textInput).toBeVisible();
    await textInput.fill("LEGEND\nPublic Tier: ALB\nData Tier: RDS");
    await textInput.blur();
    await expect(page.getByTestId("status-banner")).toContainText('Saved annotation "legend_1"');
    await expect(legendNode).toContainText("Public Tier: ALB");
    await expect(legendNode).toContainText("Data Tier: RDS");

    // Close Inspector drawer, dismiss overlapping bottom-right toasts & fit view so Legend is unobstructed before dragging.
    await page.getByLabel("Close inspector").click();
    while ((await page.getByLabel("Dismiss notification").count()) > 0) {
      await page.getByLabel("Dismiss notification").first().click();
    }
    await page.getByTestId("dock-tools").click();
    await page.getByTestId("dock-fit-view").click();
    await page.waitForTimeout(150);
    await expect.poll(async () => {
      const box = await legendNode.boundingBox();
      return box ? box.x + box.width / 2 : 9999;
    }).toBeLessThan(1360);
    await expect.poll(async () => {
      const box = await legendNode.boundingBox();
      return box ? box.y + box.height / 2 : 9999;
    }).toBeLessThan(820);

    const topoBeforePin = await main.getAttribute("data-topology-fingerprint");
    const legendBox = await legendNode.boundingBox();
    expect(legendBox).not.toBeNull();
    if (legendBox) {
      const cx = legendBox.x + legendBox.width / 2;
      const cy = legendBox.y + legendBox.height / 2;
      await page.mouse.move(cx, cy);
      await page.mouse.down();
      await page.mouse.move(cx - 90, cy - 60, { steps: 8 });
      await page.mouse.up();
    }
    await expect(page.getByTestId("status-banner")).toContainText('Saved position for "legend_1"');
    await expect(main).toHaveAttribute("data-topology-fingerprint", topoBeforePin ?? "");

    await page.reload();
    await expect(page.getByTestId("annotation-node-legend_1")).toContainText("Public Tier: ALB");

    // 3. U9-3: Select 3 horizontally non-overlapping service nodes -> Distribute H preserves topology_fingerprint.
    const distIds = await page.evaluate(() => {
      const els = Array.from(document.querySelectorAll(".react-flow__node-awsService"))
        .map((el) => ({ id: el.getAttribute("data-id") ?? "", rect: el.getBoundingClientRect() }))
        .filter((x) => x.id && x.rect.width > 0)
        .sort((a, b) => a.rect.left - b.rect.left);
      const picked: Array<{ id: string; rect: DOMRect }> = [];
      for (const item of els) {
        if (picked.length === 0 || item.rect.left > picked[picked.length - 1].rect.right + 12) {
          picked.push(item);
          if (picked.length === 3) break;
        }
      }
      return picked.map((p) => p.id);
    });
    expect(distIds).toHaveLength(3);
    const topoBeforeDist = await main.getAttribute("data-topology-fingerprint");
    await page.locator(`.react-flow__node[data-id='${distIds[0]}']`).click({ force: true });
    await page.keyboard.down("Shift");
    await page.locator(`.react-flow__node[data-id='${distIds[1]}']`).click({ force: true });
    await page.locator(`.react-flow__node[data-id='${distIds[2]}']`).click({ force: true });
    await page.keyboard.up("Shift");
    const alignBar = page.getByTestId("selection-align-bar");
    await expect(alignBar).toBeVisible();
    await expect(alignBar.getByTestId("align-distribute_h")).toBeEnabled();
    await alignBar.getByTestId("align-distribute_h").click();
    await expect(page.getByTestId("status-banner")).toContainText("Distributed 3 elements (horizontal)");
    await expect(main).toHaveAttribute("data-topology-fingerprint", topoBeforeDist ?? "");

    // 4. U9-4: Export Theme Print B&W -> SVG download uses #000000/#FFFFFF; Draw.io All Pages still succeeds cleanly.
    await page.getByRole("button", { name: /^Export$/i }).click();
    await expect(page.getByTestId("export-theme-selector")).toBeVisible();
    await page.getByTestId("export-theme-pill-minimal_bw").click();
    await expect(page.getByTestId("export-theme-selector")).toBeVisible();
    const svgPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: "Download SVG" }).click();
    const svgDownload = await svgPromise;
    expect(svgDownload.suggestedFilename()).toMatch(/\.svg$/);
    const svgPath = await svgDownload.path();
    if (svgPath) {
      const svgText = fs.readFileSync(svgPath, "utf8");
      expect(svgText).toContain("#000000");
      expect(svgText).toContain("#FFFFFF");
    }

    await page.getByRole("button", { name: /^Export$/i }).click();
    await expect(page.getByTestId("export-theme-pill-minimal_bw")).toHaveAttribute("aria-checked", "true");
    const drawioPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: "Draw.io (All Pages)" }).click();
    const drawioDownload = await drawioPromise;
    expect(drawioDownload.suggestedFilename()).toMatch(/\.drawio$/);

    const storageCounts = await page.evaluate(() => ({
      local: window.localStorage.length,
      session: window.sessionStorage.length
    }));
    expect(storageCounts).toEqual({ local: 0, session: 0 });
    expect(pageErrors).toEqual([]);
  });
});
