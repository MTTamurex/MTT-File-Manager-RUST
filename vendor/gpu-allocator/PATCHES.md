# Local lowest-index-block-first patch

Upstream: gpu-allocator 0.28.0 (crates.io), source otherwise unchanged.

Upstream searches the general memory blocks of a memory type from the highest
index to the lowest when placing a sub-allocation. On D3D12 every heap block
is charged to process commit (Private Bytes), and a block is only released
when it is completely empty.

With highest-index-first placement, every new texture fills a hole in one of
the newest blocks. While thumbnails churn (scrolling, navigating), the live
textures end up spread over all blocks and no block ever empties: after a
browsing session the File Manager held 212 MB of D3D12 heap blocks for
78 MB of live allocations.

`MemoryType::allocate` in `src/d3d12/mod.rs` and `src/vulkan/mod.rs` therefore
iterates `memory_blocks` in index order. New allocations fill the lowest
blocks first, so the highest blocks drain as textures are released and are
freed. Measured after the same browsing session: ~100 MB reserved for ~84 MB
in use.

Side effect of the same loop: when a new block is needed, it now goes into the
lowest empty slot instead of the highest one, which keeps new blocks in the
part of the list that is searched first. Dedicated allocations and the Metal
backend are unchanged.
