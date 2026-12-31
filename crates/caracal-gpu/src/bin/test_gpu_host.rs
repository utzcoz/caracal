use core::mem::{size_of, zeroed};
use core::ptr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::RawFd;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use caracal_gpu::server::{GpuServer, MAX_CONTEXTS, MAX_RESOURCES};
use caracal_proto::{
    as_bytes, check_peercred, from_bytes_copy, recv_with_fds, send_with_fds, Cr3dBatchHdr,
    Cr3dBlitCmd, Cr3dClearCmd, Cr3dCmdHdr, Cr3dCreateShaderCmd, Cr3dDestroyShaderCmd,
    Cr3dDispatchCmd, Cr3dDrawCmd, GpuReq, GpuResp, CR3D_DRAW_FLAG_CLEAR, CR3D_FILTER_LINEAR,
    CR3D_OP_BLIT, CR3D_OP_CLEAR, CR3D_OP_CREATE_SHADER, CR3D_OP_DESTROY_SHADER,
    CR3D_OP_DISPATCH_COMPUTE, CR3D_OP_DRAW, CR3D_STAGE_COMPUTE, CR3D_STAGE_FRAGMENT,
    CR3D_STAGE_VERTEX, CR3D_TOPO_TRIANGLE_LIST, CR3D_VERSION, GPU_EXEC_CAP_AHB_SYNC,
    GPU_EXEC_CAP_VK_COMPUTE, GPU_EXEC_CAP_VK_GRAPHICS, GPU_FLAG_DAMAGE_RECT, GPU_FLAG_EXPORT_TOKEN,
    GPU_FLAG_RELEASE_TOKEN, GPU_FLAG_RETURN_FENCE, GPU_OP_CONTEXT_INIT, GPU_OP_EXECBUFFER,
    GPU_OP_EXPORT_AHB, GPU_OP_EXPORT_BLOB, GPU_OP_GET_CAPS, GPU_OP_GET_PARAM, GPU_OP_IMPORT_FD,
    GPU_OP_PING, GPU_OP_RESOURCE_CREATE_3D, GPU_OP_RESOURCE_CREATE_BLOB, GPU_OP_RESOURCE_INFO,
    GPU_OP_RESOURCE_UNREF, GPU_OP_TRANSFER_FROM_HOST, GPU_OP_TRANSFER_TO_HOST, GPU_OP_WAIT,
    GPU_PARAM_AHB_SUPPORTED, GPU_PARAM_EXECBUFFER_CAPS, GPU_PARAM_MAX_CONTEXTS,
    GPU_PARAM_MAX_RESOURCES, GPU_PARAM_VULKAN_API, GPU_STATUS_ERR_INVALID,
    GPU_STATUS_ERR_UNSUPPORTED, GPU_STATUS_OK, MAGIC_CR3D, MAGIC_GPU, PROTO_VERSION,
};

// Validated SPIR-V 1.0 test shaders (glslangValidator + spirv-val --target-env vulkan1.0).
// VERT_SPV: vec3 inPos (loc 0), vec4 inColor (loc 1), mat4 mvp push_constant -> vec4 vColor.
const VERT_SPV: &[u32] = &[
    0x07230203, 0x00010000, 0x0008000b, 0x00000027, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0009000f, 0x00000000, 0x00000004, 0x6e69616d, 0x00000000, 0x0000000d, 0x00000019, 0x00000023,
    0x00000025, 0x00030003, 0x00000002, 0x000001c2, 0x00040005, 0x00000004, 0x6e69616d, 0x00000000,
    0x00060005, 0x0000000b, 0x505f6c67, 0x65567265, 0x78657472, 0x00000000, 0x00060006, 0x0000000b,
    0x00000000, 0x505f6c67, 0x7469736f, 0x006e6f69, 0x00070006, 0x0000000b, 0x00000001, 0x505f6c67,
    0x746e696f, 0x657a6953, 0x00000000, 0x00070006, 0x0000000b, 0x00000002, 0x435f6c67, 0x4470696c,
    0x61747369, 0x0065636e, 0x00070006, 0x0000000b, 0x00000003, 0x435f6c67, 0x446c6c75, 0x61747369,
    0x0065636e, 0x00030005, 0x0000000d, 0x00000000, 0x00030005, 0x00000011, 0x00004350, 0x00040006,
    0x00000011, 0x00000000, 0x0070766d, 0x00030005, 0x00000013, 0x00006370, 0x00040005, 0x00000019,
    0x6f506e69, 0x00000073, 0x00040005, 0x00000023, 0x6c6f4376, 0x0000726f, 0x00040005, 0x00000025,
    0x6f436e69, 0x00726f6c, 0x00030047, 0x0000000b, 0x00000002, 0x00050048, 0x0000000b, 0x00000000,
    0x0000000b, 0x00000000, 0x00050048, 0x0000000b, 0x00000001, 0x0000000b, 0x00000001, 0x00050048,
    0x0000000b, 0x00000002, 0x0000000b, 0x00000003, 0x00050048, 0x0000000b, 0x00000003, 0x0000000b,
    0x00000004, 0x00030047, 0x00000011, 0x00000002, 0x00040048, 0x00000011, 0x00000000, 0x00000005,
    0x00050048, 0x00000011, 0x00000000, 0x00000007, 0x00000010, 0x00050048, 0x00000011, 0x00000000,
    0x00000023, 0x00000000, 0x00040047, 0x00000019, 0x0000001e, 0x00000000, 0x00040047, 0x00000023,
    0x0000001e, 0x00000000, 0x00040047, 0x00000025, 0x0000001e, 0x00000001, 0x00020013, 0x00000002,
    0x00030021, 0x00000003, 0x00000002, 0x00030016, 0x00000006, 0x00000020, 0x00040017, 0x00000007,
    0x00000006, 0x00000004, 0x00040015, 0x00000008, 0x00000020, 0x00000000, 0x0004002b, 0x00000008,
    0x00000009, 0x00000001, 0x0004001c, 0x0000000a, 0x00000006, 0x00000009, 0x0006001e, 0x0000000b,
    0x00000007, 0x00000006, 0x0000000a, 0x0000000a, 0x00040020, 0x0000000c, 0x00000003, 0x0000000b,
    0x0004003b, 0x0000000c, 0x0000000d, 0x00000003, 0x00040015, 0x0000000e, 0x00000020, 0x00000001,
    0x0004002b, 0x0000000e, 0x0000000f, 0x00000000, 0x00040018, 0x00000010, 0x00000007, 0x00000004,
    0x0003001e, 0x00000011, 0x00000010, 0x00040020, 0x00000012, 0x00000009, 0x00000011, 0x0004003b,
    0x00000012, 0x00000013, 0x00000009, 0x00040020, 0x00000014, 0x00000009, 0x00000010, 0x00040017,
    0x00000017, 0x00000006, 0x00000003, 0x00040020, 0x00000018, 0x00000001, 0x00000017, 0x0004003b,
    0x00000018, 0x00000019, 0x00000001, 0x0004002b, 0x00000006, 0x0000001b, 0x3f800000, 0x00040020,
    0x00000021, 0x00000003, 0x00000007, 0x0004003b, 0x00000021, 0x00000023, 0x00000003, 0x00040020,
    0x00000024, 0x00000001, 0x00000007, 0x0004003b, 0x00000024, 0x00000025, 0x00000001, 0x00050036,
    0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x00050041, 0x00000014,
    0x00000015, 0x00000013, 0x0000000f, 0x0004003d, 0x00000010, 0x00000016, 0x00000015, 0x0004003d,
    0x00000017, 0x0000001a, 0x00000019, 0x00050051, 0x00000006, 0x0000001c, 0x0000001a, 0x00000000,
    0x00050051, 0x00000006, 0x0000001d, 0x0000001a, 0x00000001, 0x00050051, 0x00000006, 0x0000001e,
    0x0000001a, 0x00000002, 0x00070050, 0x00000007, 0x0000001f, 0x0000001c, 0x0000001d, 0x0000001e,
    0x0000001b, 0x00050091, 0x00000007, 0x00000020, 0x00000016, 0x0000001f, 0x00050041, 0x00000021,
    0x00000022, 0x0000000d, 0x0000000f, 0x0003003e, 0x00000022, 0x00000020, 0x0004003d, 0x00000007,
    0x00000026, 0x00000025, 0x0003003e, 0x00000023, 0x00000026, 0x000100fd, 0x00010038,
];

// FRAG_SPV: passthrough outColor = vColor.
const FRAG_SPV: &[u32] = &[
    0x07230203, 0x00010000, 0x0008000b, 0x0000000d, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0007000f, 0x00000004, 0x00000004, 0x6e69616d, 0x00000000, 0x00000009, 0x0000000b, 0x00030010,
    0x00000004, 0x00000007, 0x00030003, 0x00000002, 0x000001c2, 0x00040005, 0x00000004, 0x6e69616d,
    0x00000000, 0x00050005, 0x00000009, 0x4374756f, 0x726f6c6f, 0x00000000, 0x00040005, 0x0000000b,
    0x6c6f4376, 0x0000726f, 0x00040047, 0x00000009, 0x0000001e, 0x00000000, 0x00040047, 0x0000000b,
    0x0000001e, 0x00000000, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002, 0x00030016,
    0x00000006, 0x00000020, 0x00040017, 0x00000007, 0x00000006, 0x00000004, 0x00040020, 0x00000008,
    0x00000003, 0x00000007, 0x0004003b, 0x00000008, 0x00000009, 0x00000003, 0x00040020, 0x0000000a,
    0x00000001, 0x00000007, 0x0004003b, 0x0000000a, 0x0000000b, 0x00000001, 0x00050036, 0x00000002,
    0x00000004, 0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x0004003d, 0x00000007, 0x0000000c,
    0x0000000b, 0x0003003e, 0x00000009, 0x0000000c, 0x000100fd, 0x00010038,
];

// COMP_SPV: local_size_x=1, binding 0 src[], binding 1 dst[], push_constant {mul, add, p2, p3}.
const COMP_SPV: &[u32] = &[
    0x07230203, 0x00010000, 0x0008000b, 0x0000002d, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0006000f, 0x00000005, 0x00000004, 0x6e69616d, 0x00000000, 0x0000000b, 0x00060010, 0x00000004,
    0x00000011, 0x00000001, 0x00000001, 0x00000001, 0x00030003, 0x00000002, 0x000001c2, 0x00040005,
    0x00000004, 0x6e69616d, 0x00000000, 0x00030005, 0x00000008, 0x00000069, 0x00080005, 0x0000000b,
    0x475f6c67, 0x61626f6c, 0x766e496c, 0x7461636f, 0x496e6f69, 0x00000044, 0x00040005, 0x00000011,
    0x4274754f, 0x00006675, 0x00040006, 0x00000011, 0x00000000, 0x00747364, 0x00030005, 0x00000013,
    0x00000000, 0x00040005, 0x00000018, 0x75426e49, 0x00000066, 0x00040006, 0x00000018, 0x00000000,
    0x00637273, 0x00030005, 0x0000001a, 0x00000000, 0x00030005, 0x0000001f, 0x00004350, 0x00040006,
    0x0000001f, 0x00000000, 0x006c756d, 0x00040006, 0x0000001f, 0x00000001, 0x00646461, 0x00040006,
    0x0000001f, 0x00000002, 0x00003270, 0x00040006, 0x0000001f, 0x00000003, 0x00003370, 0x00030005,
    0x00000021, 0x00006370, 0x00040047, 0x0000000b, 0x0000000b, 0x0000001c, 0x00040047, 0x00000010,
    0x00000006, 0x00000004, 0x00030047, 0x00000011, 0x00000003, 0x00040048, 0x00000011, 0x00000000,
    0x00000019, 0x00050048, 0x00000011, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x00000013,
    0x00000019, 0x00040047, 0x00000013, 0x00000021, 0x00000001, 0x00040047, 0x00000013, 0x00000022,
    0x00000000, 0x00040047, 0x00000017, 0x00000006, 0x00000004, 0x00030047, 0x00000018, 0x00000003,
    0x00040048, 0x00000018, 0x00000000, 0x00000018, 0x00050048, 0x00000018, 0x00000000, 0x00000023,
    0x00000000, 0x00030047, 0x0000001a, 0x00000018, 0x00040047, 0x0000001a, 0x00000021, 0x00000000,
    0x00040047, 0x0000001a, 0x00000022, 0x00000000, 0x00030047, 0x0000001f, 0x00000002, 0x00050048,
    0x0000001f, 0x00000000, 0x00000023, 0x00000000, 0x00050048, 0x0000001f, 0x00000001, 0x00000023,
    0x00000004, 0x00050048, 0x0000001f, 0x00000002, 0x00000023, 0x00000008, 0x00050048, 0x0000001f,
    0x00000003, 0x00000023, 0x0000000c, 0x00040047, 0x0000002c, 0x0000000b, 0x00000019, 0x00020013,
    0x00000002, 0x00030021, 0x00000003, 0x00000002, 0x00040015, 0x00000006, 0x00000020, 0x00000000,
    0x00040020, 0x00000007, 0x00000007, 0x00000006, 0x00040017, 0x00000009, 0x00000006, 0x00000003,
    0x00040020, 0x0000000a, 0x00000001, 0x00000009, 0x0004003b, 0x0000000a, 0x0000000b, 0x00000001,
    0x0004002b, 0x00000006, 0x0000000c, 0x00000000, 0x00040020, 0x0000000d, 0x00000001, 0x00000006,
    0x0003001d, 0x00000010, 0x00000006, 0x0003001e, 0x00000011, 0x00000010, 0x00040020, 0x00000012,
    0x00000002, 0x00000011, 0x0004003b, 0x00000012, 0x00000013, 0x00000002, 0x00040015, 0x00000014,
    0x00000020, 0x00000001, 0x0004002b, 0x00000014, 0x00000015, 0x00000000, 0x0003001d, 0x00000017,
    0x00000006, 0x0003001e, 0x00000018, 0x00000017, 0x00040020, 0x00000019, 0x00000002, 0x00000018,
    0x0004003b, 0x00000019, 0x0000001a, 0x00000002, 0x00040020, 0x0000001c, 0x00000002, 0x00000006,
    0x0006001e, 0x0000001f, 0x00000006, 0x00000006, 0x00000006, 0x00000006, 0x00040020, 0x00000020,
    0x00000009, 0x0000001f, 0x0004003b, 0x00000020, 0x00000021, 0x00000009, 0x00040020, 0x00000022,
    0x00000009, 0x00000006, 0x0004002b, 0x00000014, 0x00000026, 0x00000001, 0x0004002b, 0x00000006,
    0x0000002b, 0x00000001, 0x0006002c, 0x00000009, 0x0000002c, 0x0000002b, 0x0000002b, 0x0000002b,
    0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x0004003b,
    0x00000007, 0x00000008, 0x00000007, 0x00050041, 0x0000000d, 0x0000000e, 0x0000000b, 0x0000000c,
    0x0004003d, 0x00000006, 0x0000000f, 0x0000000e, 0x0003003e, 0x00000008, 0x0000000f, 0x0004003d,
    0x00000006, 0x00000016, 0x00000008, 0x0004003d, 0x00000006, 0x0000001b, 0x00000008, 0x00060041,
    0x0000001c, 0x0000001d, 0x0000001a, 0x00000015, 0x0000001b, 0x0004003d, 0x00000006, 0x0000001e,
    0x0000001d, 0x00050041, 0x00000022, 0x00000023, 0x00000021, 0x00000015, 0x0004003d, 0x00000006,
    0x00000024, 0x00000023, 0x00050084, 0x00000006, 0x00000025, 0x0000001e, 0x00000024, 0x00050041,
    0x00000022, 0x00000027, 0x00000021, 0x00000026, 0x0004003d, 0x00000006, 0x00000028, 0x00000027,
    0x00050080, 0x00000006, 0x00000029, 0x00000025, 0x00000028, 0x00060041, 0x0000001c, 0x0000002a,
    0x00000013, 0x00000015, 0x00000016, 0x0003003e, 0x0000002a, 0x00000029, 0x000100fd, 0x00010038,
];

fn words_to_bytes(words: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(words.len() * 4);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

fn push_cr3d_cmd(batch: &mut Vec<u8>, opcode: u16, body: &[u8]) {
    let hdr = Cr3dCmdHdr {
        opcode,
        flags: 0,
        payload_len: body.len() as u32,
    };
    batch.extend_from_slice(as_bytes(&hdr));
    batch.extend_from_slice(body);
}

fn make_cr3d_batch(cmds: &[(u16, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let bh = Cr3dBatchHdr {
        magic: MAGIC_CR3D,
        version: CR3D_VERSION,
        cmd_count: cmds.len() as u16,
        flags: 0,
        reserved: 0,
    };
    out.extend_from_slice(as_bytes(&bh));
    for &(op, body) in cmds {
        push_cr3d_cmd(&mut out, op, body);
    }
    out
}

fn exec_cr3d(sock: RawFd, ctx_id: u64, batch: &[u8]) -> GpuResp {
    let mut req = make_req(GPU_OP_EXECBUFFER);
    req.ctx_id = ctx_id;
    rpc(sock, &req, batch).0
}

fn create_3d_res(sock: RawFd, ctx_id: u64, w: u32, h: u32) -> u64 {
    let mut c = make_req(GPU_OP_RESOURCE_CREATE_3D);
    c.ctx_id = ctx_id;
    c.arg0 = u64::from(w);
    c.arg1 = u64::from(h);
    c.arg2 = u64::from(w) * u64::from(h) * 4;
    let (r, _, _) = rpc(sock, &c, &[]);
    assert_eq!(r.status, GPU_STATUS_OK);
    r.value0
}

fn create_blob_res(sock: RawFd, ctx_id: u64, size: usize) -> u64 {
    let mut c = make_req(GPU_OP_RESOURCE_CREATE_BLOB);
    c.ctx_id = ctx_id;
    c.arg0 = size as u64;
    let (r, _, _) = rpc(sock, &c, &[]);
    assert_eq!(r.status, GPU_STATUS_OK);
    r.value0
}

fn read_res(sock: RawFd, ctx_id: u64, res_id: u64, len: usize) -> Vec<u8> {
    let mut r = make_req(GPU_OP_TRANSFER_FROM_HOST);
    r.ctx_id = ctx_id;
    r.res_id = res_id;
    r.arg0 = len as u64;
    let (resp, bytes, _) = rpc(sock, &r, &[]);
    assert_eq!(resp.status, GPU_STATUS_OK);
    assert_eq!(bytes.len(), len);
    bytes
}

fn write_res(sock: RawFd, ctx_id: u64, res_id: u64, data: &[u8]) {
    let mut r = make_req(GPU_OP_TRANSFER_TO_HOST);
    r.ctx_id = ctx_id;
    r.res_id = res_id;
    let (resp, _, _) = rpc(sock, &r, data);
    assert_eq!(resp.status, GPU_STATUS_OK);
}

fn test_cr3d_execution(sock: RawFd, ctx_id: u64, exec_caps: u64) -> &'static str {
    // Negative check: malformed CR3D batch must fail with ERR_INVALID.
    let mut bad = make_cr3d_batch(&[]);
    bad[6] = 0x05; // claim 5 commands in an empty batch
    assert_eq!(exec_cr3d(sock, ctx_id, &bad).status, GPU_STATUS_ERR_INVALID);

    let has_gfx = (exec_caps & GPU_EXEC_CAP_VK_GRAPHICS) != 0;
    let has_comp = (exec_caps & GPU_EXEC_CAP_VK_COMPUTE) != 0;
    if !has_gfx || !has_comp {
        return "ahb_only";
    }

    // Negative check: invalid SPIR-V bytes must be rejected.
    let mut bad_spv = Vec::new();
    let bad_hdr = Cr3dCreateShaderCmd {
        shader_id: 99,
        stage: CR3D_STAGE_VERTEX,
        code_len: 20,
    };
    bad_spv.extend_from_slice(as_bytes(&bad_hdr));
    bad_spv.extend_from_slice(&[0xDEu8; 20]);
    assert_eq!(
        exec_cr3d(
            sock,
            ctx_id,
            &make_cr3d_batch(&[(CR3D_OP_CREATE_SHADER, &bad_spv)])
        )
        .status,
        GPU_STATUS_ERR_INVALID
    );

    // 1. Full clear + partial clear verifying pixels outside rect are preserved.
    let clear_res = create_3d_res(sock, ctx_id, 64, 64);
    let full_clear = Cr3dClearCmd {
        res_id: clear_res as u32,
        r: 0.0,
        g: 0.0,
        b: 1.0,
        a: 1.0,
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    };
    let part_clear = Cr3dClearCmd {
        res_id: clear_res as u32,
        r: 0.0,
        g: 1.0,
        b: 0.0,
        a: 1.0,
        x: 16,
        y: 16,
        w: 32,
        h: 32,
    };
    let clr_batch = make_cr3d_batch(&[
        (CR3D_OP_CLEAR, as_bytes(&full_clear)),
        (CR3D_OP_CLEAR, as_bytes(&part_clear)),
    ]);
    assert_eq!(exec_cr3d(sock, ctx_id, &clr_batch).status, GPU_STATUS_OK);
    let cpix = read_res(sock, ctx_id, clear_res, 64 * 64 * 4);
    let px = |buf: &[u8], w: usize, x: usize, y: usize| -> [u8; 4] {
        let i = (y * w + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    };
    let corner = px(&cpix, 64, 2, 2);
    assert!(
        corner[2] > 240 && corner[0] < 15 && corner[1] < 15,
        "corner clear mismatch: {corner:?}"
    );
    let mid = px(&cpix, 64, 32, 32);
    assert!(
        mid[1] > 240 && mid[0] < 15 && mid[2] < 15,
        "partial clear mismatch: {mid:?}"
    );

    // 2. Create vertex + fragment + compute shaders.
    let vs_bytes = words_to_bytes(VERT_SPV);
    let fs_bytes = words_to_bytes(FRAG_SPV);
    let cs_bytes = words_to_bytes(COMP_SPV);
    let mk_sh = |id: u32, stage: u32, code: &[u8]| -> Vec<u8> {
        let mut v = Vec::with_capacity(12 + code.len());
        let h = Cr3dCreateShaderCmd {
            shader_id: id,
            stage,
            code_len: code.len() as u32,
        };
        v.extend_from_slice(as_bytes(&h));
        v.extend_from_slice(code);
        v
    };
    let sh_vs = mk_sh(1, CR3D_STAGE_VERTEX, &vs_bytes);
    let sh_fs = mk_sh(2, CR3D_STAGE_FRAGMENT, &fs_bytes);
    let sh_cs = mk_sh(3, CR3D_STAGE_COMPUTE, &cs_bytes);
    let sh_batch = make_cr3d_batch(&[
        (CR3D_OP_CREATE_SHADER, &sh_vs),
        (CR3D_OP_CREATE_SHADER, &sh_fs),
        (CR3D_OP_CREATE_SHADER, &sh_cs),
    ]);
    assert_eq!(exec_cr3d(sock, ctx_id, &sh_batch).status, GPU_STATUS_OK);

    // 3. Graphics draw: centered red triangle on dark blue background.
    let verts: [f32; 21] = [
        0.0, -0.6, 0.0, 1.0, 0.0, 0.0, 1.0, // top
        0.6, 0.6, 0.0, 1.0, 0.0, 0.0, 1.0, // bottom-right
        -0.6, 0.6, 0.0, 1.0, 0.0, 0.0, 1.0, // bottom-left
    ];
    let mut vbo_bytes = Vec::with_capacity(verts.len() * 4);
    for f in verts {
        vbo_bytes.extend_from_slice(&f.to_le_bytes());
    }
    let vbo_res = create_blob_res(sock, ctx_id, vbo_bytes.len());
    write_res(sock, ctx_id, vbo_res, &vbo_bytes);

    let identity: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let draw_res = create_3d_res(sock, ctx_id, 64, 64);
    let draw_cmd = Cr3dDrawCmd {
        target_res_id: draw_res as u32,
        vbo_res_id: vbo_res as u32,
        vert_shader_id: 1,
        frag_shader_id: 2,
        vbo_offset: 0,
        vertex_stride: 28,
        vertex_count: 3,
        topology: CR3D_TOPO_TRIANGLE_LIST,
        flags: CR3D_DRAW_FLAG_CLEAR,
        clear_rgba: [0.0, 0.0, 0.4, 1.0],
        push_constants: identity,
    };
    let draw_batch = make_cr3d_batch(&[(CR3D_OP_DRAW, as_bytes(&draw_cmd))]);
    assert_eq!(exec_cr3d(sock, ctx_id, &draw_batch).status, GPU_STATUS_OK);
    let dpix = read_res(sock, ctx_id, draw_res, 64 * 64 * 4);
    let center = px(&dpix, 64, 32, 32);
    let bg = px(&dpix, 64, 2, 2);
    assert!(
        center[0] > 230 && center[1] < 20 && center[2] < 20,
        "draw center not red: {center:?}"
    );
    assert!(
        bg[2] > 80 && bg[0] < 20,
        "draw corner not dark blue: {bg:?}"
    );

    // 4. Blit 64x64 -> 32x32 linear.
    let blit_dst = create_3d_res(sock, ctx_id, 32, 32);
    let blit_cmd = Cr3dBlitCmd {
        src_res_id: draw_res as u32,
        dst_res_id: blit_dst as u32,
        src_x: 0,
        src_y: 0,
        src_w: 64,
        src_h: 64,
        dst_x: 0,
        dst_y: 0,
        dst_w: 32,
        dst_h: 32,
        filter: CR3D_FILTER_LINEAR,
    };
    let blit_batch = make_cr3d_batch(&[(CR3D_OP_BLIT, as_bytes(&blit_cmd))]);
    assert_eq!(exec_cr3d(sock, ctx_id, &blit_batch).status, GPU_STATUS_OK);
    let bpix = read_res(sock, ctx_id, blit_dst, 32 * 32 * 4);
    let b_center = px(&bpix, 32, 16, 16);
    let b_bg = px(&bpix, 32, 1, 1);
    assert!(
        b_center[0] > 200 && b_center[1] < 40,
        "blit center not red: {b_center:?}"
    );
    assert!(
        b_bg[2] > 80 && b_bg[0] < 30,
        "blit corner not blue: {b_bg:?}"
    );

    // 5. Compute dispatch: dst[i] = src[i] * 3 + 7 for 16 u32 elements.
    let n = 16usize;
    let src_bytes: Vec<u8> = (0u32..n as u32)
        .flat_map(|i| (i * 2 + 1).to_le_bytes())
        .collect();
    let ssbo0 = create_blob_res(sock, ctx_id, n * 4);
    let ssbo1 = create_blob_res(sock, ctx_id, n * 4);
    write_res(sock, ctx_id, ssbo0, &src_bytes);
    write_res(sock, ctx_id, ssbo1, &vec![0u8; n * 4]);
    let disp_cmd = Cr3dDispatchCmd {
        comp_shader_id: 3,
        ssbo0_res_id: ssbo0 as u32,
        ssbo1_res_id: ssbo1 as u32,
        group_x: n as u32,
        group_y: 1,
        group_z: 1,
        push_constants: [3, 7, 0, 0],
    };
    let disp_batch = make_cr3d_batch(&[(CR3D_OP_DISPATCH_COMPUTE, as_bytes(&disp_cmd))]);
    assert_eq!(exec_cr3d(sock, ctx_id, &disp_batch).status, GPU_STATUS_OK);
    let out_bytes = read_res(sock, ctx_id, ssbo1, n * 4);
    for i in 0..n {
        let got = u32::from_le_bytes([
            out_bytes[i * 4],
            out_bytes[i * 4 + 1],
            out_bytes[i * 4 + 2],
            out_bytes[i * 4 + 3],
        ]);
        let expected = ((i as u32) * 2 + 1) * 3 + 7;
        assert_eq!(got, expected, "compute mismatch at index {i}");
    }

    // 6. Repeat clear + draw + compute loop (8 frames) to exercise cached
    // render passes, pipeline layouts, pipelines, and staging buffer reuse.
    for frame in 0..8u32 {
        let f_clr = Cr3dClearCmd {
            res_id: clear_res as u32,
            r: 0.0,
            g: 0.0,
            b: 1.0,
            a: 1.0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
        let f_disp = Cr3dDispatchCmd {
            comp_shader_id: 3,
            ssbo0_res_id: ssbo0 as u32,
            ssbo1_res_id: ssbo1 as u32,
            group_x: n as u32,
            group_y: 1,
            group_z: 1,
            push_constants: [3, 7 + frame, 0, 0],
        };
        let frame_batch = make_cr3d_batch(&[
            (CR3D_OP_CLEAR, as_bytes(&f_clr)),
            (CR3D_OP_DRAW, as_bytes(&draw_cmd)),
            (CR3D_OP_DISPATCH_COMPUTE, as_bytes(&f_disp)),
        ]);
        assert_eq!(exec_cr3d(sock, ctx_id, &frame_batch).status, GPU_STATUS_OK);
        let f_out = read_res(sock, ctx_id, ssbo1, n * 4);
        let got0 = u32::from_le_bytes([f_out[0], f_out[1], f_out[2], f_out[3]]);
        assert_eq!(got0, 3 + 7 + frame, "cached compute mismatch frame {frame}");
    }
    let f_dpix = read_res(sock, ctx_id, draw_res, 64 * 64 * 4);
    let f_center = px(&f_dpix, 64, 32, 32);
    assert!(
        f_center[0] > 230 && f_center[1] < 20 && f_center[2] < 20,
        "cached draw center not red: {f_center:?}"
    );

    // 7. Destroy vertex shader and verify cached pipeline eviction & draw failure.
    let dest = Cr3dDestroyShaderCmd { shader_id: 1 };
    let dest_batch = make_cr3d_batch(&[(CR3D_OP_DESTROY_SHADER, as_bytes(&dest))]);
    assert_eq!(exec_cr3d(sock, ctx_id, &dest_batch).status, GPU_STATUS_OK);
    assert_eq!(
        exec_cr3d(sock, ctx_id, &draw_batch).status,
        GPU_STATUS_ERR_INVALID
    );

    // 8. Re-create vertex shader and draw again to verify clean cache repopulation.
    let sh_vs_re = mk_sh(4, CR3D_STAGE_VERTEX, &vs_bytes);
    let re_draw = Cr3dDrawCmd {
        vert_shader_id: 4,
        ..draw_cmd
    };
    let re_batch = make_cr3d_batch(&[
        (CR3D_OP_CREATE_SHADER, &sh_vs_re),
        (CR3D_OP_DRAW, as_bytes(&re_draw)),
    ]);
    assert_eq!(exec_cr3d(sock, ctx_id, &re_batch).status, GPU_STATUS_OK);

    // Leave shaders 2 and 3 allocated so disconnect cleanup is exercised.
    for rid in [clear_res, draw_res, vbo_res, blit_dst, ssbo0, ssbo1] {
        let mut u = make_req(GPU_OP_RESOURCE_UNREF);
        u.ctx_id = ctx_id;
        u.res_id = rid;
        assert_eq!(rpc(sock, &u, &[]).0.status, GPU_STATUS_OK);
    }
    "vk_3d_pass"
}

fn connect_unix(path: &Path) -> RawFd {
    let bytes = path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    assert!(bytes.len() < addr.sun_path.len());
    addr.sun_family = libc::AF_UNIX as _;
    unsafe {
        ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    assert!(fd >= 0);
    let len = (size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    let rc = unsafe { libc::connect(fd, (&addr as *const libc::sockaddr_un).cast(), len) };
    assert_eq!(rc, 0, "connect failed: {}", std::io::Error::last_os_error());
    fd
}

fn write_all(fd: RawFd, data: &[u8]) {
    let mut off = 0;
    while off < data.len() {
        let n = unsafe {
            libc::send(
                fd,
                data[off..].as_ptr().cast(),
                data.len() - off,
                libc::MSG_NOSIGNAL,
            )
        };
        assert!(n > 0, "send failed");
        off += n as usize;
    }
}

fn recv_exact_fd(fd: RawFd, buf: &mut [u8]) -> Option<RawFd> {
    let mut off = 0;
    let mut got_fd: Option<RawFd> = None;
    while off < buf.len() {
        let mut fds = [-1 as RawFd; 4];
        let (n, fd_count) = recv_with_fds(fd, &mut buf[off..], &mut fds).expect("recv_with_fds");
        assert!(n > 0, "unexpected EOF");
        for &rfd in &fds[..fd_count] {
            if got_fd.is_none() && rfd >= 0 {
                got_fd = Some(rfd);
            } else if rfd >= 0 {
                unsafe {
                    libc::close(rfd);
                }
            }
        }
        off += n;
    }
    got_fd
}

fn rpc_with_fd(
    sock: RawFd,
    req: &GpuReq,
    payload: &[u8],
    send_fd: Option<RawFd>,
) -> (GpuResp, Vec<u8>, Option<RawFd>) {
    let mut full = *req;
    full.magic = MAGIC_GPU;
    full.version = PROTO_VERSION;
    full.payload_len = payload.len() as u32;

    if let Some(sfd) = send_fd {
        send_with_fds(sock, as_bytes(&full), &[sfd]).expect("send_with_fds");
    } else {
        write_all(sock, as_bytes(&full));
    }
    if !payload.is_empty() {
        write_all(sock, payload);
    }

    let mut hdr_buf = [0u8; size_of::<GpuResp>()];
    let mut fd_opt = recv_exact_fd(sock, &mut hdr_buf);
    let resp = from_bytes_copy::<GpuResp>(&hdr_buf).expect("GpuResp decode");
    assert_eq!(resp.magic, MAGIC_GPU);
    assert_eq!(resp.version, PROTO_VERSION);

    let mut out = vec![0u8; resp.payload_len as usize];
    if !out.is_empty() {
        let extra = recv_exact_fd(sock, &mut out);
        if fd_opt.is_none() {
            fd_opt = extra;
        } else if let Some(f) = extra {
            unsafe {
                libc::close(f);
            }
        }
    }
    (resp, out, fd_opt)
}

fn rpc(sock: RawFd, req: &GpuReq, payload: &[u8]) -> (GpuResp, Vec<u8>, Option<RawFd>) {
    rpc_with_fd(sock, req, payload, None)
}

fn make_req(opcode: u16) -> GpuReq {
    GpuReq {
        magic: MAGIC_GPU,
        version: PROTO_VERSION,
        opcode,
        ..Default::default()
    }
}

fn pread_all(fd: RawFd, len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; len];
    let mut off = 0;
    while off < len {
        let n = unsafe { libc::pread(fd, buf[off..].as_mut_ptr().cast(), len - off, off as _) };
        assert!(n > 0, "pread failed");
        off += n as usize;
    }
    buf
}

fn make_memfd_with_data(data: &[u8]) -> RawFd {
    let fd = unsafe {
        libc::syscall(
            libc::SYS_memfd_create,
            c"caracal-import".as_ptr(),
            libc::MFD_CLOEXEC,
        ) as RawFd
    };
    assert!(fd >= 0, "memfd_create failed");
    assert_eq!(unsafe { libc::ftruncate(fd, data.len() as libc::off_t) }, 0);
    let n = unsafe { libc::pwrite(fd, data.as_ptr().cast(), data.len(), 0) };
    assert_eq!(n, data.len() as isize);
    fd
}

fn main() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let temp_dir =
        std::env::temp_dir().join(format!("caracal-gpu-test-{}-{nonce}", std::process::id()));
    let mut server =
        GpuServer::start(&temp_dir, cfg!(target_os = "android")).expect("GpuServer::start failed");

    // Verify directory 0700 and socket 0600 permissions.
    let dir_mode = std::fs::metadata(&temp_dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700, "caps dir must be 0700");
    let sock_mode = std::fs::metadata(server.socket_path())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_mode, 0o600, "gpu.sock must be 0600");

    // Client 1: exercise ALL 14 opcodes.
    let sock = connect_unix(server.socket_path());
    let uid = unsafe { libc::getuid() };
    assert_eq!(check_peercred(sock, uid), Ok(()));
    assert_eq!(
        check_peercred(sock, uid.wrapping_add(1)),
        Err(-libc::EACCES)
    );

    // 1. PING
    let mut r = make_req(GPU_OP_PING);
    r.arg0 = 0x1234_5678_9ABC_DEF0;
    let (resp, _, _) = rpc(sock, &r, &[]);
    assert_eq!(resp.status, GPU_STATUS_OK);
    assert_eq!(resp.value0, r.arg0);

    // 2. GET_PARAM (all 5 keys + unsupported key)
    for (key, expected) in [
        (
            GPU_PARAM_VULKAN_API,
            Some(u64::from(server.gpu_info().api_version)),
        ),
        (GPU_PARAM_AHB_SUPPORTED, None),
        (GPU_PARAM_MAX_CONTEXTS, Some(MAX_CONTEXTS as u64)),
        (GPU_PARAM_MAX_RESOURCES, Some(MAX_RESOURCES as u64)),
        (GPU_PARAM_EXECBUFFER_CAPS, None),
    ] {
        let mut p = make_req(GPU_OP_GET_PARAM);
        p.arg0 = key;
        let (pr, _, _) = rpc(sock, &p, &[]);
        assert_eq!(pr.status, GPU_STATUS_OK);
        if let Some(exp) = expected {
            assert_eq!(pr.value0, exp);
        }
    }
    let mut cap_req = make_req(GPU_OP_GET_PARAM);
    cap_req.arg0 = GPU_PARAM_EXECBUFFER_CAPS;
    let exec_caps = rpc(sock, &cap_req, &[]).0.value0;
    assert_ne!(exec_caps & GPU_EXEC_CAP_AHB_SYNC, 0);
    let mut bad_param = make_req(GPU_OP_GET_PARAM);
    bad_param.arg0 = 9999;
    assert_eq!(
        rpc(sock, &bad_param, &[]).0.status,
        GPU_STATUS_ERR_UNSUPPORTED
    );

    // 3. GET_CAPS
    let (caps_resp, caps_bytes, _) = rpc(sock, &make_req(GPU_OP_GET_CAPS), &[]);
    assert_eq!(caps_resp.status, GPU_STATUS_OK);
    let caps = String::from_utf8(caps_bytes).expect("utf8 caps");
    assert!(caps.contains("vulkan="));
    assert!(caps.contains("device="));
    assert!(caps.contains("ahb="));

    // 4. CONTEXT_INIT
    let (ctx_resp, _, _) = rpc(sock, &make_req(GPU_OP_CONTEXT_INIT), &[]);
    assert_eq!(ctx_resp.status, GPU_STATUS_OK);
    let ctx_id = ctx_resp.value0;
    assert!(ctx_id > 0);

    // 5. RESOURCE_CREATE_3D
    let mut c3d = make_req(GPU_OP_RESOURCE_CREATE_3D);
    c3d.ctx_id = ctx_id;
    c3d.arg0 = 32;
    c3d.arg1 = 16;
    c3d.arg2 = 32 * 16 * 4;
    let (r3d, _, _) = rpc(sock, &c3d, &[]);
    assert_eq!(r3d.status, GPU_STATUS_OK);
    let res3d_id = r3d.value0;
    assert!(res3d_id > 0);

    // 6. RESOURCE_CREATE_BLOB
    let mut cblob = make_req(GPU_OP_RESOURCE_CREATE_BLOB);
    cblob.ctx_id = ctx_id;
    cblob.arg0 = 4096;
    let (rblob, _, _) = rpc(sock, &cblob, &[]);
    assert_eq!(rblob.status, GPU_STATUS_OK);
    let blob_id = rblob.value0;
    assert!(blob_id > 0);

    // 8. RESOURCE_INFO
    let mut info = make_req(GPU_OP_RESOURCE_INFO);
    info.ctx_id = ctx_id;
    info.res_id = res3d_id;
    let (ir, _, _) = rpc(sock, &info, &[]);
    assert_eq!(ir.status, GPU_STATUS_OK);
    assert_eq!(ir.value0, 32 * 16 * 4);
    assert_eq!(ir.value1, 32 | (16 << 32));

    // 12. TRANSFER_TO_HOST
    let payload: Vec<u8> = (0..(32 * 16 * 4)).map(|i| (i * 13 + 7) as u8).collect();
    let mut xto = make_req(GPU_OP_TRANSFER_TO_HOST);
    xto.ctx_id = ctx_id;
    xto.res_id = res3d_id;
    let (xtor, _, _) = rpc(sock, &xto, &payload);
    assert_eq!(xtor.status, GPU_STATUS_OK);
    assert_eq!(xtor.value0, payload.len() as u64);

    // 13. TRANSFER_FROM_HOST
    let mut xfrom = make_req(GPU_OP_TRANSFER_FROM_HOST);
    xfrom.ctx_id = ctx_id;
    xfrom.res_id = res3d_id;
    xfrom.arg0 = payload.len() as u64;
    let (xfr, readback, _) = rpc(sock, &xfrom, &[]);
    assert_eq!(xfr.status, GPU_STATUS_OK);
    assert_eq!(readback, payload);

    // 9. EXPORT_BLOB
    let mut exp = make_req(GPU_OP_EXPORT_BLOB);
    exp.ctx_id = ctx_id;
    exp.res_id = res3d_id;
    let (expr, _, exp_fd) = rpc(sock, &exp, &[]);
    assert_eq!(expr.status, GPU_STATUS_OK);
    assert_eq!(expr.value0, payload.len() as u64);
    let efd = exp_fd.expect("EXPORT_BLOB must send fd");
    let fd_bytes = pread_all(efd, payload.len());
    unsafe {
        libc::close(efd);
    }
    assert_eq!(fd_bytes, payload);

    // 10. IMPORT_FD
    let import_data: Vec<u8> = (0..1024).map(|i| 0xA5 ^ (i as u8)).collect();
    let imp_fd = make_memfd_with_data(&import_data);
    let mut imp = make_req(GPU_OP_IMPORT_FD);
    imp.ctx_id = ctx_id;
    imp.arg0 = import_data.len() as u64;
    let (impr, _, _) = rpc_with_fd(sock, &imp, &[], Some(imp_fd));
    unsafe {
        libc::close(imp_fd);
    }
    assert_eq!(impr.status, GPU_STATUS_OK);
    let imported_id = impr.value0;
    assert!(imported_id > 0);

    let mut imp_read = make_req(GPU_OP_TRANSFER_FROM_HOST);
    imp_read.ctx_id = ctx_id;
    imp_read.res_id = imported_id;
    imp_read.arg0 = import_data.len() as u64;
    let (irr, imp_bytes, _) = rpc(sock, &imp_read, &[]);
    assert_eq!(irr.status, GPU_STATUS_OK);
    assert_eq!(imp_bytes, import_data);

    // 11. EXECBUFFER (including partial damage rect + fence request flags)
    let mut exec = make_req(GPU_OP_EXECBUFFER);
    exec.ctx_id = ctx_id;
    exec.res_id = res3d_id;
    let (exr, _, _) = rpc(sock, &exec, b"CMD_STREAM_TEST");
    assert_eq!(exr.status, GPU_STATUS_OK);
    let fence_id = exr.value0;
    assert!(fence_id > 0);

    let mut exec_dmg = make_req(GPU_OP_EXECBUFFER);
    exec_dmg.ctx_id = ctx_id;
    exec_dmg.res_id = res3d_id;
    exec_dmg.flags = GPU_FLAG_DAMAGE_RECT | GPU_FLAG_RETURN_FENCE;
    exec_dmg.arg0 = 4 | (2 << 32);
    exec_dmg.arg1 = 16 | (8 << 32);
    let (exdr, _, exdr_fd) = rpc(sock, &exec_dmg, &[]);
    assert_eq!(exdr.status, GPU_STATUS_OK);
    assert!(exdr.value0 > fence_id);
    if let Some(ffd) = exdr_fd {
        unsafe { libc::close(ffd) };
    }

    // 14. WAIT
    let mut wait = make_req(GPU_OP_WAIT);
    wait.ctx_id = ctx_id;
    wait.fence_id = fence_id;
    assert_eq!(rpc(sock, &wait, &[]).0.status, GPU_STATUS_OK);
    let mut bad_wait = make_req(GPU_OP_WAIT);
    bad_wait.fence_id = fence_id + 9999;
    assert_eq!(rpc(sock, &bad_wait, &[]).0.status, GPU_STATUS_ERR_INVALID);

    // 15. EXPORT_AHB token export & release
    let mut ahb_exp = make_req(GPU_OP_EXPORT_AHB);
    ahb_exp.ctx_id = ctx_id;
    ahb_exp.res_id = res3d_id;
    ahb_exp.flags = GPU_FLAG_EXPORT_TOKEN;
    let (tok_r, _, _) = rpc(sock, &ahb_exp, &[]);
    assert_eq!(tok_r.status, GPU_STATUS_OK);
    assert!(tok_r.value0 > 0);
    let mut ahb_rel = make_req(GPU_OP_EXPORT_AHB);
    ahb_rel.flags = GPU_FLAG_RELEASE_TOKEN;
    ahb_rel.arg0 = tok_r.value0;
    assert_eq!(rpc(sock, &ahb_rel, &[]).0.status, GPU_STATUS_OK);

    // 7. RESOURCE_UNREF
    for rid in [res3d_id, blob_id, imported_id] {
        let mut unref = make_req(GPU_OP_RESOURCE_UNREF);
        unref.ctx_id = ctx_id;
        unref.res_id = rid;
        assert_eq!(rpc(sock, &unref, &[]).0.status, GPU_STATUS_OK);
    }
    assert_eq!(rpc(sock, &info, &[]).0.status, GPU_STATUS_ERR_INVALID);

    // 16. CR3D Vulkan 3D graphics, compute, blit, clear & negative validation tests.
    let cr3d_status = test_cr3d_execution(sock, ctx_id, exec_caps);

    // 1 MiB transfer throughput sanity check (16 roundtrips).
    let bench_size = 1024 * 1024usize;
    let bench_iters = 16usize;
    let mut cbench = make_req(GPU_OP_RESOURCE_CREATE_BLOB);
    cbench.ctx_id = ctx_id;
    cbench.arg0 = bench_size as u64;
    let (rbench, _, _) = rpc(sock, &cbench, &[]);
    assert_eq!(rbench.status, GPU_STATUS_OK);
    let bench_id = rbench.value0;
    let bench_payload: Vec<u8> = (0..bench_size).map(|i| (i & 0xFF) as u8).collect();
    let bench_start = std::time::Instant::now();
    for _ in 0..bench_iters {
        let mut bxto = make_req(GPU_OP_TRANSFER_TO_HOST);
        bxto.ctx_id = ctx_id;
        bxto.res_id = bench_id;
        let (br, _, _) = rpc(sock, &bxto, &bench_payload);
        assert_eq!(br.status, GPU_STATUS_OK);

        let mut bxfrom = make_req(GPU_OP_TRANSFER_FROM_HOST);
        bxfrom.ctx_id = ctx_id;
        bxfrom.res_id = bench_id;
        bxfrom.arg0 = bench_size as u64;
        let (br2, out2, _) = rpc(sock, &bxfrom, &[]);
        assert_eq!(br2.status, GPU_STATUS_OK);
        assert_eq!(out2.len(), bench_size);
    }
    let elapsed_s = bench_start.elapsed().as_secs_f64().max(1e-6);
    let total_mb = (bench_size * bench_iters * 2) as f64 / (1024.0 * 1024.0);
    let mb_per_s = total_mb / elapsed_s;
    let mut unref_bench = make_req(GPU_OP_RESOURCE_UNREF);
    unref_bench.ctx_id = ctx_id;
    unref_bench.res_id = bench_id;
    assert_eq!(rpc(sock, &unref_bench, &[]).0.status, GPU_STATUS_OK);

    // Leave one dangling resource before disconnect to test cleanup.
    let (leak_res, _, _) = rpc(sock, &cblob, &[]);
    assert_eq!(leak_res.status, GPU_STATUS_OK);
    unsafe {
        libc::close(sock);
    }

    // Wait briefly for server to reap client 1.
    for _ in 0..50 {
        if server.active_clients() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(server.active_clients(), 0);

    // Client 2: reconnect after client 1 disconnect and verify server is healthy.
    let sock2 = connect_unix(server.socket_path());
    let mut p2 = make_req(GPU_OP_PING);
    p2.arg0 = 0x55AA;
    let (p2r, _, _) = rpc(sock2, &p2, &[]);
    assert_eq!(p2r.status, GPU_STATUS_OK);
    assert_eq!(p2r.value0, 0x55AA);
    unsafe {
        libc::close(sock2);
    }

    assert!(server.request_count() >= 14);
    server.stop();
    assert!(
        !server.socket_path().exists(),
        "socket should be unlinked on stop"
    );
    let _ = std::fs::remove_dir_all(&temp_dir);

    println!(
        "GPU_HOST_TEST_PASS caps=\"{caps}\" cr3d={cr3d_status} requests={} mb_per_s={mb_per_s:.1}",
        server.request_count()
    );
}
