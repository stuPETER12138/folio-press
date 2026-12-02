# 压力测试：当 Markdown 不听话

这是一份故意写得很过分的文档：十二列的表、超长公式、竖图、横图、LR 流程图、三十行代码，以及一个没有空格的超长 URL。它用来检查排版引擎在真实世界里的边界，而不是只服务一份漂亮的示例。

## 十二列：每一列都很重要

| 序号 | 模块 | 输入 | 输出 | 延迟 | 内存 | 线程 | 失败率 | 重试 | 监控 | 负责人 | 备注 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 01 | Markdown 解析 | UTF-8 文本 | AST | 3 ms | 12 MB | 1 | 0.00% | 否 | 是 | 林 | 容错优先 |
| 02 | 公式转换 | LaTeX | Typst math | 8 ms | 18 MB | 2 | 0.12% | 是 | 是 | 周 | 缓存命中 |
| 03 | 图片解码 | PNG/JPEG/SVG | RGBA | 24 ms | 64 MB | 4 | 0.40% | 是 | 是 | 陈 | 48 MB 上限 |
| 04 | 表格布局 | 单元格 | 列宽 | 11 ms | 6 MB | 1 | 0.00% | 否 | 否 | 林 | 内容权重 |
| 05 | 分页 | 块序列 | 页面 | 19 ms | 9 MB | 1 | 0.00% | 否 | 是 | 周 | 避孤行 |
| 06 | PDF 导出 | 页面 | PDF | 120 ms | 32 MB | 1 | 0.05% | 是 | 是 | 陈 | 矢量子集 |
| 07 | 流程图 | Mermaid | SVG | 16 ms | 8 MB | 1 | 0.20% | 否 | 是 | 林 | 仅 flowchart |
| 08 | 字体回退 | 字符 | 字形 | 2 ms | 4 MB | 1 | 0.00% | 否 | 否 | 周 | 系统中文字体 |
| 09 | 缓存 | 资源键 | 字节 | 1 ms | 96 MB | 1 | 0.00% | 否 | 是 | 陈 | LRU 待做 |
| 10 | 主题 | 设置 | 样式 | 0 ms | 1 MB | 1 | 0.00% | 否 | 否 | 林 | 五种主色 |
| 11 | 导出队列 | 任务 | 文件 | 5 ms | 2 MB | 2 | 0.10% | 是 | 是 | 周 | 单线程编译 |
| 12 | 错误诊断 | 编译错误 | 行列号 | 1 ms | 1 MB | 1 | 0.00% | 否 | 是 | 陈 | 精确到列 |

表格之后应该还有正文。如果这张表把页面撑破，说明列宽算法还不够好；如果每个字都缩成蚂蚁，说明缩放策略太激进。理想的状态是：表格仍然可读，页面没有横向溢出，表头在跨页时重复。

## 一个很长的公式

$$
\begin{aligned}
\mathcal{L}(\theta) &= \sum_{i=1}^{N} \left( y_i - f_\theta(x_i) \right)^2 + \lambda \sum_{j=1}^{M} \theta_j^2 \\
&= \sum_{i=1}^{N} y_i^2 - 2 \sum_{i=1}^{N} y_i f_\theta(x_i) + \sum_{i=1}^{N} f_\theta(x_i)^2 + \lambda \lVert \theta \rVert_2^2
\end{aligned}
$$

公式右侧不能碰到页边，也不能因为太长而被裁切。行内公式 $a^2 + b^2 = c^2$ 应该和文字保持同样的基线。

## 一张横图

![一张横向的抽象图](../assets/sample-hero.png)

横图很宽，但高度不大。排版器应该按正文宽度缩放，并把说明文字留在同一页。

## 一张竖图

![一张竖向的研究图](../assets/sample-figure.png)

竖图很高，可能需要单独占一段版面。宁可让它整体移到下一页，也不要把图片裁掉，或者把说明文字留在上一页。

## LR 流程图

```mermaid
flowchart LR
    A[读取文件] --> B{编码有效?}
    B -->|是| C[解析 Markdown]
    B -->|否| D[提示错误]
    C --> E[生成 Typst]
    E --> F[分页]
    F --> G[导出 PDF]
    D --> A
```

横向流程图应该按可用宽度缩放。如果图太宽，文字要保持最小可读字号，而不是无限缩小。

## 三十行代码

```rust
pub fn layout(page: &Page, blocks: &[Block]) -> Vec<Frame> {
    let mut frames = Vec::new();
    for block in blocks {
        if !fits(page.remaining(), block) {
            frames.push(page.break_before(block));
        }
        frames.push(page.place(block));
    }
    frames
}

pub fn measure(block: &Block, width: f32) -> Size {
    match block {
        Block::Paragraph(p) => measure_paragraph(p, width),
        Block::Table(t) => measure_table(t, width),
        Block::Image(i) => measure_image(i, width),
        Block::Code(c) => measure_code(c, width),
        Block::Math(m) => measure_math(m, width),
    }
}
```

代码块如果在页尾放不下，应该整体移到下一页；如果确实很长，再允许在行间断开。

## 没有空格的链接

https://example.com/this/is/a/very/long/url/that/should/not/overflow/the/right/margin/even/though/it/has/no/spaces/and/keeps/going/for/a/while

链接必须在页边之前换行。做不到的话，正文会出现横向滚动条，纸面上就是灾难。

> 引用的作用是打破正文的单调，但不能喧宾夺主。它可以很长，也可以包含列表：
>
> - 第一层意思
> - 第二层意思
> - 第三层意思

最后一段。页面底部应该留出呼吸空间，而不是把最后一行挤成一条缝。
